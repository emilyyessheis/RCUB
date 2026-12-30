// author: @buthot
// RCUB - MCUB-fork (testing 2.4.8) rewritten in Rust from scratch.
// Design, command names, config format and texts follow the original.
#![recursion_limit = "256"]
mod fetch;
mod inline;
mod loader;
mod mirror;
mod pymodules;
mod registry;
mod system;
mod web;
use registry::COMMANDS;
use grammers_client::Client;
use grammers_client::message::InputMessage;
// Inner message type everywhere: update::Message only derefs to
// it, and an owner-sent copy (admin/sudo commands) exists only as
// message::Message -- it cannot be wrapped back into an update.
use grammers_client::message::Message;
use grammers_client::update::Update;
use grammers_mtsender::{SenderPool, UpdatesConfiguration};
use grammers_session::storages::SqliteSession;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const VERSION: &str = "2.4.24";
type R<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Config {
    api_id: i64,
    api_hash: String,
    phone: Option<String>,
    #[serde(default)] test_phone: Option<String>,
    #[serde(default)] test_bot_token: Option<String>,
    #[serde(default = "def_prefix")] command_prefix: String,
    #[serde(default)] aliases: HashMap<String, String>,
    #[serde(default, rename = "2fa_enabled")] two_fa_enabled: bool,
    #[serde(default = "def_health")] healthcheck_interval: u64,
    #[serde(default)] developer_chat_id: Option<i64>,
    #[serde(default = "def_lang")] language: String,
    #[serde(default)] proxy: Option<serde_json::Value>,
    #[serde(default)] inline_bot_token: Option<String>,
    #[serde(default)] inline_bot_username: Option<String>,
    #[serde(default = "def_dbv")] db_version: u64,
    #[serde(default)] web_panel_token: Option<String>,
    #[serde(default)] repositories: Vec<String>,
    #[serde(default)] sudo: Vec<i64>,
    #[serde(default)] admins: Vec<i64>,
    #[serde(default)] hidden_modules: Vec<String>,
    #[serde(flatten)] extra: HashMap<String, serde_json::Value>,
}
fn def_prefix() -> String { ".".into() }
fn def_health() -> u64 { 30 }
fn def_lang() -> String { "en".into() }
fn def_dbv() -> u64 { 2 }

fn cfg_path() -> PathBuf {
    std::env::var("RCUB_CONFIG").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("config.json"))
}
const PLACEHOLDER_API_ID: i64 = 12345678;
const PLACEHOLDER_API_HASH: &str = "0123456789abcdef0123456789abcdef";
const PLACEHOLDER_PHONE: &str = "+10000000000";

fn placeholder_config() -> Config {
    Config {
        api_id: PLACEHOLDER_API_ID,
        api_hash: PLACEHOLDER_API_HASH.into(),
        phone: Some(PLACEHOLDER_PHONE.into()),
        test_phone: None,
        test_bot_token: None,
        command_prefix: def_prefix(),
        aliases: HashMap::new(),
        two_fa_enabled: false,
        healthcheck_interval: def_health(),
        developer_chat_id: None,
        language: def_lang(),
        proxy: None,
        inline_bot_token: None,
        inline_bot_username: None,
        db_version: def_dbv(),
        web_panel_token: None,
        repositories: Vec::new(),
        sudo: Vec::new(),
        admins: Vec::new(),
        hidden_modules: Vec::new(),
        extra: HashMap::new(),
    }
}

/// The example config (or a half-filled one) must not count as
/// configured: the wizard / MCUB import / console prompt take over
/// instead of logging in with fake credentials.
fn config_is_placeholder(c: &Config) -> bool {
    c.api_id <= 0
        || c.api_id == PLACEHOLDER_API_ID
        || c.api_hash.trim().is_empty()
        || c.api_hash == PLACEHOLDER_API_HASH
        || c.phone.as_deref().map(|p| p.trim().is_empty() || p == PLACEHOLDER_PHONE).unwrap_or(true)
}

fn json_str(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).map(|x| x.trim().to_string()).filter(|x| !x.is_empty())
}

/// Merge the account fields of an original MCUB config into `c`.
/// Returns the imported field names (never values: api_hash / phone /
/// inline token are secrets and must not reach the log).
fn import_mcub_fields(c: &mut Config, v: &serde_json::Value) -> Vec<&'static str> {
    let mut imported = Vec::new();
    let api_id = v.get("api_id").and_then(|x| {
        x.as_i64().or_else(|| x.as_str().and_then(|s| s.trim().parse().ok()))
    });
    let api_hash = json_str(v, "api_hash").filter(|h| h != PLACEHOLDER_API_HASH);
    let phone = json_str(v, "phone").filter(|p| p != PLACEHOLDER_PHONE);
    // Credentials only as a complete, non-placeholder triple.
    match (api_id, api_hash, phone) {
        (Some(id), Some(hash), Some(phone)) if id > 0 && id != PLACEHOLDER_API_ID => {
            c.api_id = id;
            c.api_hash = hash;
            c.phone = Some(phone);
            imported.extend(["api_id", "api_hash", "phone"]);
        }
        _ => return imported,
    }
    // Base prefix is "." (def_prefix): an imported MCUB prefix must
    // not override it; .setprefix changes it explicitly.
    c.command_prefix = def_prefix();
    for key in ["prefix_base_v2", "prefix_base_v3", "prefix_base_v4", "prefix_base_v5", "prefix_base_v6", "prefix_base_v7"] {
        c.extra.insert(key.into(), serde_json::Value::Bool(true));
    }
    if let Some(lang) = json_str(v, "language").or_else(|| json_str(v, "lang")) {
        c.language = lang;
        imported.push("language");
    }
    if let Some(token) = json_str(v, "inline_bot_token") {
        c.inline_bot_token = Some(token);
        imported.push("inline_bot_token");
        if let Some(username) = json_str(v, "inline_bot_username") {
            c.inline_bot_username = Some(username.trim_start_matches('@').to_string());
            imported.push("inline_bot_username");
        }
    }
    imported
}

/// Candidate original-MCUB configs: ~/MCUB-fork/config.json first,
/// then ~/.MCUB (config.json, */config.json, */.backup-config.json).
fn mcub_import_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return out };
    out.push(home.join("MCUB-fork").join("config.json"));
    let mcub = home.join(".MCUB");
    out.push(mcub.join("config.json"));
    if let Ok(rd) = std::fs::read_dir(&mcub) {
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            out.push(dir.join("config.json"));
            out.push(dir.join(".backup-config.json"));
        }
    }
    out
}

/// When the RCUB config is still the placeholder, adopt the account
/// from an existing MCUB install and persist it (0600). No-op when
/// RCUB is already configured or no usable MCUB config exists.
fn import_mcub_config(c: &mut Config) -> bool {
    if !config_is_placeholder(c) {
        return false;
    }
    for path in mcub_import_candidates() {
        if path == cfg_path() {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        let imported = import_mcub_fields(c, &value);
        if !imported.is_empty() {
            println!(
                " [booting]: imported {} from {} (values not logged)",
                imported.join(", "),
                path.display()
            );
            save_config(c);
            return true;
        }
    }
    false
}

/// Base prefix is "." (original config.example.json).
/// v3: configs written by older builds / the MCUB import carry "?"
/// plus a stale prefix_set_by_user marker, so the marker alone
/// cannot be trusted: one-time reset to ".".
/// v4/v6: device configs that already ran the earlier migration
/// still came back with command_prefix "w" (stray
/// .setprefix/cfg/module config write after it, then every
/// load_config reload adopted it and man rendered "w<cmd>"): roll
/// "w" back to "." once per migration, in command_prefix and
/// owner_prefixes alike. v6 repeats the rollback for configs that
/// already carry prefix_base_v5 with a stuck "w". Other explicit
/// prefixes survive; an explicit .setprefix after v6 persists
/// (every setprefix writer sets prefix_base_v6).
/// Returns true when the config changed and must be persisted.
fn migrate_prefix_base(c: &mut Config) -> bool {
    let flag = |c: &Config, key: &str| {
        c.extra.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
    };
    let (v3, v6, v7) = (flag(c, "prefix_base_v3"),
        flag(c, "prefix_base_v6"), flag(c, "prefix_base_v7"));
    if v3 && v6 && v7 {
        return false;
    }
    let stuck = c.command_prefix.clone();
    // v7: global "w" again (banner Prefix: w, man w<cmd>) while a
    // sudo's personal prefix is legitimately "w" (wp/wcfg): roll
    // only command_prefix back to ".", never owner_prefixes.
    if !v3 || (!v7 && stuck == "w") {
        c.command_prefix = def_prefix();
    }
    if let Some(owners) = c.extra.get_mut("owner_prefixes")
        .and_then(|v| v.as_object_mut())
    {
        for v in owners.values_mut() {
            // Personal prefixes are intentional (sudo "w"): only
            // the pre-v3 stray import values are reset here.
            let reset = !v3 && (v.as_str() == Some("?")
                || v.as_str() == Some(stuck.as_str()));
            if reset {
                *v = serde_json::Value::String(def_prefix());
            }
        }
    }
    if !v3 {
        c.extra.remove("prefix_set_by_user");
    }
    for key in ["prefix_base_v2", "prefix_base_v3", "prefix_base_v4", "prefix_base_v5", "prefix_base_v6", "prefix_base_v7"] {
        c.extra.insert(key.into(), serde_json::Value::Bool(true));
    }
    true
}

/// tester start_emoji is always href premium form: rewrite an
/// already-stored `<tg-emoji ...>` / plain-shortcut value (and the
/// dynamic low/high pair) in config.json once, in place. Idempotent:
/// an already-href value compares equal and nothing is written.
fn migrate_tester_start_emoji_href(c: &mut Config) -> bool {
    let Some(tester) = c.extra.get_mut("module_configs")
        .and_then(|v| v.get_mut("tester"))
        .and_then(|v| v.as_object_mut())
    else {
        return false;
    };
    let mut changed = false;
    if let Some(v) = tester.get_mut("start_emoji") {
        let raw = match &*v {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        };
        if let Some(raw) = raw {
            let href = system::tester_start_emoji_href(&raw);
            if v.as_str() != Some(href.as_str()) {
                *v = serde_json::Value::String(href);
                changed = true;
            }
        }
    }
    if let Some(v) = tester.get_mut("start_emoji_dynamically") {
        match &mut *v {
            serde_json::Value::String(s) => {
                let href = system::tester_dynamic_emojis_href(s);
                if *s != href {
                    *s = href;
                    changed = true;
                }
            }
            serde_json::Value::Object(obj) => {
                for key in ["low_emoji", "high_emoji"] {
                    if let Some(serde_json::Value::String(s)) = obj.get_mut(key) {
                        let href = system::tester_start_emoji_href(s);
                        if *s != href {
                            *s = href;
                            changed = true;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    changed
}

fn load_config() -> R<Config> {
    let p = cfg_path();
    let mut c: Config = if p.exists() {
        serde_json::from_str(&std::fs::read_to_string(&p)?)
            .unwrap_or_else(|_| placeholder_config())
    } else {
        placeholder_config()
    };
    // MCUB_* env credentials complete/override the file (config.py).
    if let Ok(v) = std::env::var("MCUB_API_ID") {
        if let Ok(id) = v.trim().parse::<i64>() { c.api_id = id; }
    }
    if let Ok(v) = std::env::var("MCUB_API_HASH") {
        if !v.trim().is_empty() { c.api_hash = v; }
    }
    if let Ok(v) = std::env::var("MCUB_PHONE") {
        if !v.trim().is_empty() { c.phone = Some(v); }
    }
    import_mcub_config(&mut c);
    let prefix_changed = migrate_prefix_base(&mut c);
    let tester_changed = migrate_tester_start_emoji_href(&mut c);
    if (prefix_changed || tester_changed) && !config_is_placeholder(&c) {
        save_config(&c);
    }
    // RCUB_PREFIX is an output sync for the Python sidecar, never an
    // input override: a stale env value would resurrect the old
    // prefix on every config reload after .setprefix.
    Ok(c)
}
fn save_config(c: &Config) {
    if let Ok(s) = serde_json::to_string_pretty(c) {
        let path = cfg_path();
        if std::fs::write(&path, s).is_ok() {
            web::lock_file(&path);
        }
    }
}

/// api_protection interceptor: call BEFORE an MTProto request.
/// `false` = raise/drop, do not send. limit_action=wait has already
/// slept inside system::api_record_request, like the original _call
/// wrapper. Method names are Telethon-style (SendMessage, EditMessage,
/// JoinChannel, ...) because the policy lists match on them.
fn api_gate(method: &str) -> Result<(), String> {
    if system::api_record_request(method) {
        Ok(())
    } else {
        Err(format!("API_PROTECTION_BLOCKED: {method}"))
    }
}
fn prompt(label: &str) -> String {
    print!("{label}");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    let _ = std::io::stdin().lock().read_line(&mut s);
    s.trim().to_string()
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
fn git_head_info() -> (String, String) {
    // log_bot.py get_git_commit/detect_branch without spawning git:
    // read .git/HEAD + packed-refs when RCUB runs from a checkout.
    let head = std::fs::read_to_string(".git/HEAD").unwrap_or_default();
    let head = head.trim();
    if let Some(r) = head.strip_prefix("ref: ") {
        let branch = r.rsplit('/').next().unwrap_or(r).to_string();
        let sha = std::fs::read_to_string(format!(".git/{r}")).unwrap_or_default();
        let sha = sha.trim();
        if sha.len() >= 7 {
            return (sha[..7].to_string(), branch);
        }
        if let Ok(packed) = std::fs::read_to_string(".git/packed-refs") {
            for line in packed.lines() {
                if line.ends_with(r) && line.len() >= 7 {
                    return (line[..7].to_string(), branch);
                }
            }
        }
        return ("unknown".into(), branch);
    }
    if head.len() >= 7 {
        return (head[..7].to_string(), "detached".into());
    }
    ("unknown".into(), "rust".into())
}
fn log_startup_text(prefix: &str, lang: &str, error_load_modules: usize) -> String {
    // log_bot.py send_startup_message default_message, RCUB branding.
    let (sha, branch) = git_head_info();
    let ru = lang == "ru";
    let started = if ru { "запущен!" } else { "started!" };
    let update_status = if ru { "Статус обновления" } else { "Update status" };
    let up_to_date = if ru { "✅ Актуально" } else { "✅ Up to date" };
    let prefix_word = if ru { "Префикс" } else { "Prefix" };
    let mut text = format!(
        "<b>RCUB</b> <b>{VERSION}</b> {started}\n<blockquote><b>{} GitHub commit SHA:</b> <code>{sha}</code>\n{} <b>{update_status}:</b> <i><b>{up_to_date}</b></i>\n{} <b>branch:</b> <code>{branch}</code>\n{} <b>Version Module:</b> <code>1.1.0</code> (<code>log_bot</code>)",
        tg("5368585403467048206", "🔭"), tg("5467480195143310096", "🎩"),
        tg("5436275698664759373", "🌂"), tg("5472164874886846699", "✨"));
    if error_load_modules > 0 {
        text += &format!("\n{} <b>Error load modules:</b> <code>{error_load_modules}</code></blockquote>",
            tg("5467928559664242360", "❗"));
    } else {
        text += "</blockquote>";
    }
    text += &format!("\n{} <b><i>{prefix_word}:</i></b> <code>{prefix}</code>",
        tg("5426900601101374618", "🧿"));
    text
}
/// Canonical user-modules directory: RCUB_MODULES_DIR override, else
/// <cwd>/modules_loaded (absolute, created on demand). main, system,
/// web and the sidecar must agree on this one path; CWD *.py files
/// are never user modules.
fn modules_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("RCUB_MODULES_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    std::env::current_dir()
        .map(|d| d.join("modules_loaded"))
        .unwrap_or_else(|_| PathBuf::from("modules_loaded"))
}
fn ensure_modules_dir() -> PathBuf {
    let dir = modules_dir();
    let _ = std::fs::create_dir_all(&dir);
    dir
}
/// Display names of user modules (instance name preferred over file
/// stem, one row per module) from system meta; identity resolution
/// for um/unlm/reload goes through resolve_module_entry instead.
fn user_modules() -> Vec<String> {
    let mut v = system::user_modules();
    v.sort();
    v.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    v
}
/// Honest man fallback when rich/inline is unavailable: the old
/// plain blockquote module list must never reappear.
fn man_no_inline_text(lang: &str) -> &'static str {
    if lang == "ru" {
        "❌ Нет inline результатов"
    } else {
        "❌ No inline results"
    }
}

async fn run_shell(cmd: &str) -> String {
    let mut child = match tokio::process::Command::new("sh")
        .arg("-c").arg(cmd)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return format!("❌ {e}"),
    };
    let out = tokio::time::timeout(
        Duration::from_secs(120), child.wait_with_output()).await
        .map_err(|_| "timeout".to_string())
        .and_then(|r| r.map_err(|e| e.to_string()));
    match out {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(
                &o.stdout[..o.stdout.len().min(65536)]).to_string();
            s += &String::from_utf8_lossy(&o.stderr);
            if s.trim().is_empty() { s = "✅".into(); }
            if s.len() > 3800 { s.truncate(3800); }
            s
        }
        Err(e) => format!("❌ {e}"),
    }
}

/// Premium emoji ids from the original MCUB emoji dicts
/// (core/modules/*.py), for plain emoji in system texts.
const PREMIUM_EMOJI: &[(&str, &str)] = &[
    ("👩‍💻", "5301033874367717956"),
    ("⚗️", "5332654441508119011"),
    ("🕳️", "5470015630302287916"),
    ("Ⓜ️", "5469945764069280010"),
    ("🌩️", "5134201302888219205"),
    ("⚠️", "5409235172979672859"),
    ("🌪️", "5300999883996536855"),
    ("☺️", "6010179991944305029"),
    ("☑️", "5454096630372379732"),
    ("✏️", "5334673106202010226"),
    ("❄️", "5453892731094973831"),
    ("⚙️", "5332654441508119011"),
    ("⬇️", "5469785308386041323"),
    ("▪️", "5404696015318054899"),
    ("☃️", "5471950641918121951"),
    ("⌨️", "5472111548572900003"),
    ("☁️", "5359954476607521990"),
    ("🗑️", "5380186498827373381"),
    ("📦", "5399898266265475100"),
    ("🥀", "5208923808169222461"),
    ("🔭", "5429283852684124412"),
    ("📝", "5334882760735598374"),
    ("🗑", "5348118479847333898"),
    ("🚫", "5431895003821513760"),
    ("❌", "5370843963559254781"),
    ("🧿", "5426900601101374618"),
    ("💬", "5465300082628763143"),
    ("🎯", "5379679518740978720"),
    ("❓", "5469903029144657419"),
    ("🃏", "5298499667569425533"),
    ("💠", "5404366668635865453"),
    ("💔", "4915853119839011973"),
    ("🔮", "5445259009311391329"),
    ("📡", "5289698618154955773"),
    ("🧪", "5134183530313548836"),
    ("🔬", "4904936030232117798"),
    ("🧬", "5368513458469878442"),
    ("🔷", "5406786135382845849"),
    ("🔶", "5406792732452613826"),
    ("🧩", "5359785904535774578"),
    ("🌐", "4906943755644306322"),
    ("⛔", "4918014360267260850"),
    ("🏓", "5469913852462242978"),
    ("🪩", "5426900601101374618"),
    ("🐉", "5470088387048266598"),
    ("🚂", "6021351236240938822"),
    ("🛸", "5888894642400795884"),
    ("🍀", "5395325195542078574"),
    ("🪬", "5368585403467048206"),
    ("📁", "5433653135799228968"),
    ("📚", "5373098009640836781"),
    ("📖", "5226512880362332956"),
    ("💼", "5359785904535774578"),
    ("🖨", "5386494631112353009"),
    ("➕", "5226945370684140473"),
    ("➖", "5229113891081956317"),
    ("🗯", "5465132703458270101"),
    ("🧊", "5404728536810398694"),
    ("📎", "5377844313575150051"),
    ("🗳", "5359741159566484212"),
    ("🗂", "5431736674147114227"),
    ("📰", "5433982607035474385"),
    ("🔍", "5429283852684124412"),
    ("📋", "5431736674147114227"),
    ("🔢", "5465154440287757794"),
    ("🔙", "5332600281970517875"),
    ("✅", "5118861066981344121"),
    ("🔄", "5332600281970517875"),
    ("🔧", "5332654441508119011"),
    ("💻", "5300928913956938544"),
    ("❕", "6010326080961910759"),
    ("🐱", "6010053926064232198"),
    ("🔜", "5893368370530621889"),
    ("🟠", "5328311576736833844"),
    ("🔺", "5348171325124943057"),
    ("💫", "5352775628850505976"),
    ("🫨", "5249119354825487565"),
    ("😖", "5370843963559254781"),
    ("💾", "5269353173390225894"),
    ("⏳", "5426958067763804056"),
    ("🗿", "4904687665158292410"),
    ("💡", "5411134407517964108"),
    ("📂", "5217444336089714383"),
    ("📤", "5253526631221307799"),
    ("🛡", "5253671358734281000"),
    ("😇", "5404521025465518254"),
    ("🤓", "5465154440287757794"),
    ("🌩", "5370947515220761242"),
    ("💖", "5332630862137685609"),
    ("🤖", "5372981976804366741"),
    ("🧳", "5326015457155620929"),
    ("🔗", "5411527152212411235"),
    ("🎩", "5467480195143310096"),
    ("🌂", "5436275698664759373"),
    ("❗", "5467928559664242360"),
    ("🎮", "5332762073388578651"),
    ("❔", "5332762073388578651"),
    ("🤔", "5411243692960810848"),
    ("👾", "5303396278179210513"),
    ("👁", "5228686859663585439"),
    ("🌎", "5397575638146110953"),
    ("🌳", "5449918202718985124"),
    ("🎉", "5435933711893797296"),
    ("🪄", "5260426225599405269"),
    ("📔", "5334882760735598374"),
    ("🧮", "5472404950673791399"),
    ("🔎", "5377844313575150051"),
    ("📕", "5433653135799228968"),
    ("💭", "5465143921912846619"),
    ("🉐", "5470088387048266598"),
    ("🢂", "5350813992732338949"),
    ("🔔", "5413720894091851002"),
    ("🔘", "5310041868191407556"),
    ("🐢", "5350813992732338949"),
    ("🛰", "5321304062715517873"),
    ("🔐", "5447644880824181073"),
    ("🫧", "5085121109574025951"),
];

/// Wrap plain premium emoji in href form, leaving emoji already
/// inside a tg://emoji anchor (tg()) untouched.
fn hrefify_emoji(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    loop {
        if let Some(start) = rest.find("<a href=\"tg://emoji?id=") {
            if let Some(close) = rest[start..].find("</a>") {
                out.push_str(&hrefify_plain(&rest[..start]));
                out.push_str(&rest[start..start + close + 4]);
                rest = &rest[start + close + 4..];
                continue;
            }
        }
        out.push_str(&hrefify_plain(rest));
        break;
    }
    out
}

fn hrefify_plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // Emoji inside <pre>/<code> (install log, deps list) stay plain,
    // like the original: the log is escaped text, not markup.
    let mut raw_depth = 0usize;
    while !rest.is_empty() {
        // Never touch tag interiors (attributes may contain emoji).
        if rest.starts_with('<') {
            if let Some(end) = rest.find('>') {
                let tag = rest[..=end].to_lowercase();
                if tag.starts_with("<pre") || tag.starts_with("<code") {
                    raw_depth += 1;
                } else if (tag.starts_with("</pre")
                    || tag.starts_with("</code")) && raw_depth > 0
                {
                    raw_depth -= 1;
                }
                out.push_str(&rest[..=end]);
                rest = &rest[end + 1..];
                continue;
            }
        }
        if raw_depth > 0 {
            let ch_len = rest.chars().next().map(|c| c.len_utf8()).unwrap_or(1);
            out.push_str(&rest[..ch_len]);
            rest = &rest[ch_len..];
            continue;
        }
        let mut matched = false;
        for (emoji, id) in PREMIUM_EMOJI {
            if let Some(tail) = rest.strip_prefix(emoji) {
                out.push_str("<a href=\"tg://emoji?id=");
                out.push_str(id);
                out.push_str("\">");
                out.push_str(emoji);
                out.push_str("</a>");
                rest = tail;
                matched = true;
                break;
            }
        }
        if !matched {
            let ch_len = rest.chars().next().map(|c| c.len_utf8()).unwrap_or(1);
            out.push_str(&rest[..ch_len]);
            rest = &rest[ch_len..];
        }
    }
    out
}

static OWNER_PREMIUM: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Userbot HTML input with premium-emoji conversion like the
/// original: tg-emoji/href -> CustomEmoji with Premium, href
/// downgrade without (exteraGram renders href as premium).
fn html_input(html: &str) -> InputMessage {
    html_input_preview(html, true)
}

fn html_input_preview(html: &str, link_preview: bool) -> InputMessage {
    let premium = OWNER_PREMIUM.load(std::sync::atomic::Ordering::Relaxed);
    let (mut text, mut entities) = grammers_client::parsers::parse_html_message(
        &preprocess_premium_html(&hrefify_emoji(html)));
    if looks_like_html(&text) {
        // Rich tags survived the parser: convert to plain-message
        // HTML and reparse instead of showing raw markup.
        let converted = inline::rich_html_to_plain_html(html);
        let (text2, entities2) = grammers_client::parsers::parse_html_message(
            &preprocess_premium_html(&hrefify_emoji(&converted)));
        if looks_like_html(&text2) {
            text = inline::html_to_plain(&converted);
            entities = Vec::new();
        } else {
            text = text2;
            entities = entities2;
        }
    }
    InputMessage::new()
        .text(text)
        .fmt_entities(convert_premium_entities(entities, premium, None))
        .link_preview(link_preview)
}

async fn edit(msg: &Message, html: &str) -> bool {
    if api_gate("EditMessage").is_err() {
        return false;
    }
    if msg.edit(html_input(html)).await.is_ok() {
        return true;
    }
    // Honest Telegram-limit fallback: a full cfg value can push
    // the rendered message past Telegram's 4096-char cap. The
    // value itself is never cut in config.json -- only this
    // render degrades, instead of the edit silently failing.
    if html.chars().count() > 4000 {
        return msg
            .edit(html_input(&loader::truncate_html(html, 4000)))
            .await
            .is_ok();
    }
    false
}

/// Edit without link preview: .update header is a masked GitHub
/// link and must not grow a webpage preview card.
async fn edit_no_preview(msg: &Message, html: &str) -> bool {
    if api_gate("EditMessage").is_err() {
        return false;
    }
    msg.edit(html_input_preview(html, false)).await.is_ok()
}

/// Peer ref carrying the access hash for sending into the chat a
/// message came from. `peer_id().to_ambient_ref()` has no hash, so
/// messages.sendMessage into a supergroup or a sudo's PM failed
/// with PEER_ID_INVALID (guest copy of wp/wcfg never landed). The
/// update's peer map / session cache has the real ref.
async fn cached_message_peer_ref(
    msg: &Message,
) -> grammers_session::types::PeerRef {
    if let Ok(Some(peer_ref)) = msg.peer_ref().await {
        return peer_ref;
    }
    msg.peer_id().to_ambient_ref()
}

/// Last-resort peer ref from the dialog list (fresh access hash),
/// for when the cached ref is missing or stale (PEER_ID_INVALID).
async fn dialog_peer_ref(
    client: &Client,
    peer_id: grammers_session::types::PeerId,
) -> Option<grammers_session::types::PeerRef> {
    let mut iter = client.iter_dialogs().limit(200);
    loop {
        match iter.next().await {
            Ok(Some(dialog)) if dialog.peer_id() == peer_id => {
                return Some(dialog.peer_ref());
            }
            Ok(Some(_)) => {}
            _ => return None,
        }
    }
}

/// Premium emoji in href form: exteraGram renders
/// `tg://emoji?id=` TextUrl entities as premium emoji, and the
/// inline/rich layer converts href back to `<tg-emoji>` for bot
/// forms. Plain `<tg-emoji>` in a userbot edit is dropped by the
/// grammers HTML parser, leaving the plain fallback.
fn tg(id: &str, fallback: &str) -> String {
    format!("<a href=\"tg://emoji?id={id}\">{fallback}</a>")
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Resolve a command name through aliases (chains, target arguments and
/// `$args`), like the original dispatcher. Returns (name, args).
fn resolve_alias(
    raw_name: &str,
    args: &str,
    aliases: &HashMap<String, String>,
) -> (String, String) {
    let strip = |v: &str| v.trim_start_matches(['.', '?', '!', '/']).to_string();
    let mut name = strip(&raw_name.to_lowercase());
    let mut args = args.to_string();
    for _ in 0..8 {
        let Some(target) = aliases.get(&name)
            .or_else(|| aliases.iter()
                .find(|(k, _)| strip(&k.to_lowercase()) == name)
                .map(|(_, v)| v)) else { break };
        let target = strip(target.trim());
        let target = if target.contains("$args") {
            target.replace("$args", &args)
        } else if args.is_empty() {
            target.clone()
        } else {
            format!("{target} {args}")
        };
        let mut parts = target.splitn(2, char::is_whitespace);
        name = parts.next().unwrap_or("").to_lowercase();
        args = parts.next().unwrap_or("").trim().to_string();
    }
    (name, args)
}

const BUILTIN_COMMANDS: &[&str] = &[
    "ping", "man", "help", "iman", "manhide", "manunhide", "info", "mcub",
    "mcubinfo", "sh", "py", "js", "rb", "id", "setprefix", "addalias",
    "delalias", "aliases", "installation", "support", "source", "addrepo",
    "delrepo", "iload", "im", "loadmod", "lm", "dlm", "um", "unloadmod",
    "ulm", "unlm", "reload", "freezing", "restart", "stop", "clearcache",
    "clearmodules", "cleardb",
];

/// Shared context for Python client actions and form rendering:
/// session, Premium flag (custom-emoji vs tg://emoji downgrade),
/// inline-bot username and the upload_file handle registry.
struct ActionCtx {
    session: Arc<SqliteSession>,
    // Atomics: ctx exists before auth completes so the Python
    // sidecar can load modules in parallel with connect/get_me.
    premium: std::sync::atomic::AtomicBool,
    owner_id: std::sync::atomic::AtomicI64,
    me_json: tokio::sync::Mutex<Option<Json>>,
    bot_username: tokio::sync::Mutex<Option<String>>,
    uploaded: tokio::sync::Mutex<HashMap<String, UploadedHandle>>,
}

impl ActionCtx {
    fn premium(&self) -> bool {
        self.premium.load(std::sync::atomic::Ordering::Relaxed)
    }
    fn owner_id(&self) -> i64 {
        self.owner_id.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[derive(Clone)]
struct UploadedHandle {
    uploaded: grammers_client::media::Uploaded,
    path: PathBuf,
    name: String,
    size: u64,
}

struct State {
    cfg: tokio::sync::Mutex<Config>,
    start: Instant,
    me_id: grammers_session::types::PeerId,
    client: Client,
    ctx: Arc<ActionCtx>,
    py: Option<Arc<pymodules::PyModules>>,
    /// Command dedup: (chat_id, message_id) seen within 300 s, shared by
    /// NewMessage and MessageEdited (original dispatcher TTL/cap).
    seen: tokio::sync::Mutex<HashMap<(i64, i32, String), Instant>>,
    /// Inline-bot shared state (forms/callbacks/inline handlers).
    inline_shared: Arc<inline::InlineShared>,
    bot_id: tokio::sync::Mutex<Option<i64>>,
    /// tester ping statistics: (last, count, sum, min, max) in ms.
    ping_stats: tokio::sync::Mutex<Option<(f64, u64, f64, f64, f64)>>,
    /// clear* two-step confirmation: kind -> (chat_id, armed_at).
    clear_pending: tokio::sync::Mutex<HashMap<String, (i64, Instant)>>,
    /// `.freezing` gate: command handling waits until this instant.
    frozen_until: tokio::sync::Mutex<Option<Instant>>,
    /// Terminal slots keyed per (chat_id, slot), like terminal.py.
    term_slots: tokio::sync::Mutex<HashMap<(i64, String), Arc<TermSlot>>>,
    dlm_pending: tokio::sync::Mutex<HashMap<String, DlmPending>>,
    dlm_cache: tokio::sync::Mutex<HashMap<String, (Instant, String, Vec<String>)>>,
    /// Serializes install/um/unlm/reload/addrepo/clearmodules file
    /// phases (backup -> write -> reload -> rollback).
    install_lock: tokio::sync::Mutex<()>,
    /// Guest follow-up (dispatcher.py `_guest_commands_by_message`,
    /// TTL 3600): (chat_id, message_id) -> guest command, for the
    /// trigger message and for the posted guest answer.
    guest_followup: tokio::sync::Mutex<HashMap<(i64, i64), (String, Instant)>>,
    /// Guest answers posted, not yet seen as via_bot updates:
    /// (chat_id, command, posted_at) FIFO for follow-up mapping.
    guest_pending: tokio::sync::Mutex<Vec<(i64, String, Instant)>>,
    /// Inline guest article Execute buttons (handlers.py
    /// `_guest_inline_article`): token -> (sender, cmd, invocation, at).
    guest_exec: tokio::sync::Mutex<HashMap<String, (i64, String, String, Instant)>>,
}

impl State {
    /// Mark a command message; false when it is a duplicate delivery or
    /// an edit of an already-executed command (300 s TTL, cap 2048).
    async fn dedup_mark(&self, chat_id: i64, message_id: i32, text: &str) -> bool {
        // Key includes the text: editing ?ping into .ping (prefix
        // change) is a new command, not a duplicate delivery.
        let key = (chat_id, message_id, text.to_string());
        let mut seen = self.seen.lock().await;
        let now = Instant::now();
        seen.retain(|_, t| now.duration_since(*t) < Duration::from_secs(300));
        if seen.contains_key(&key) {
            return false;
        }
        if seen.len() >= 2048 {
            if let Some(oldest) = seen.iter().min_by_key(|(_, t)| *t).map(|(k, _)| k.clone()) {
                seen.remove(&oldest);
            }
        }
        seen.insert(key, now);
        true
    }
    async fn dedup_unmark(&self, chat_id: i64, message_id: i32) {
        self.seen.lock().await
            .retain(|(c, m, _), _| !(*c == chat_id && *m == message_id));
    }
    async fn freeze_gate(&self) {
        let until = *self.frozen_until.lock().await;
        if let Some(until) = until {
            let now = Instant::now();
            if until > now {
                tokio::time::sleep(until - now).await;
            }
        }
    }
    fn owner_id(&self) -> i64 {
        self.me_id.bare_id().unwrap_or(0)
    }
    /// (role, rules) for a sender, from live config + tsec rules.
    async fn role_and_rules(&self, sender: i64) -> (String, Vec<system::Rule>, String, String) {
        let (mut admins, mut sudo, mut prefix, mut lang) = {
            let c = self.cfg.lock().await;
            (c.admins.clone(), c.sudo.clone(), c.command_prefix.clone(), c.language.clone())
        };
        // config.json is the source of truth for roles: addsudo /
        // sec-form / web writes land there first, and a stale
        // in-memory copy made a freshly added sudo/admin a guest
        // until some unrelated command reloaded the config.
        let cfg_json = system::load_config_json();
        if let Some(ids) = cfg_json.get("admins") {
            admins = ids.ids();
        }
        if let Some(ids) = cfg_json.get("sudo") {
            sudo = ids.ids();
        }
        if let Some(p) = cfg_json.get("command_prefix")
            .and_then(|v| v.as_str()).filter(|p| !p.is_empty())
        {
            prefix = p.to_string();
        }
        if let Some(l) = cfg_json.get("language")
            .and_then(|v| v.as_str()).filter(|l| !l.is_empty())
        {
            lang = l.to_string();
        }
        let bot_id = *self.bot_id.lock().await;
        let role = system::role_of_ex(sender, self.owner_id(), &admins, &sudo, bot_id).to_string();
        let rules = system::collect_rules(&cfg_json, sender);
        (role, rules, prefix, lang)
    }
}

/// Watchers receive every new message (commands included, via_bot too),
/// in parallel with the command dispatcher like the original.
fn spawn_watcher(client: Client, msg: Message, st: Arc<State>, outgoing: bool) {
    let Some(py) = st.py.clone() else { return };
    // No watchers and no newmessage/chataction handlers: do not queue
    // every message behind the single sidecar mutex ahead of commands.
    if py.watcher_count() == 0
        && !py.event_types().iter()
            .any(|t| t == "newmessage" || t == "chataction")
    {
        return;
    }
    tokio::spawn(async move {
        let text = msg.text().to_string();
        let sender = msg.sender_id().and_then(|p| p.bare_id()).unwrap_or(0);
        let outputs = py
            .watcher_full(&text, msg.peer_id().bot_api_dialog_id().unwrap_or(0),
                          sender, outgoing, msg.id() as i64, watcher_extra(&msg))
            .await;
        let _ = outgoing;
        render_py_outputs(&client, &msg, &st, outputs).await;
    });
}

/// Module event handlers (`@event`/`@on`/`@raw_handler`) for updates
/// that are not new messages. Service messages are NOT sent through
/// here: `spawn_watcher` -> `watcher_full` already fans them out to
/// `chataction` handlers in the sidecar (single fire, like Telethon).
/// Edited messages go through here in parallel with the command
/// dispatcher, exactly like watchers do for new messages.
fn spawn_py_event_msg(client: Client, msg: Message, st: Arc<State>, event_type: &'static str) {
    let Some(py) = st.py.clone() else { return };
    if !py.event_types().iter().any(|t| t == event_type || t == "raw") {
        return;
    }
    tokio::spawn(async move {
        let mut extra = message_json(&msg);
        extra["message_id"] = serde_json::json!(msg.id());
        let outputs = py.event(event_type, extra).await;
        render_py_outputs(&client, &msg, &st, outputs).await;
    });
}

/// Deleted/raw updates have no anchor message: outputs render detached
/// (explicit chat_id from the handler, else the update's own chat).
fn spawn_py_event_detached(
    client: Client,
    st: Arc<State>,
    event_type: &'static str,
    extra: serde_json::Value,
    fallback_chat_id: i64,
) {
    let Some(py) = st.py.clone() else { return };
    if !py.event_types().iter().any(|t| t == event_type || t == "raw") {
        return;
    }
    tokio::spawn(async move {
        let outputs = py.event(event_type, extra).await;
        render_py_outputs_detached(&client, &st, outputs, fallback_chat_id).await;
    });
}

/// Bot-API dialog id for a bare channel id (`-100<id>`).
fn channel_dialog_id(channel_id: i64) -> i64 {
    -(1_000_000_000_000i64 + channel_id)
}

/// Bot-API dialog id for a TL peer (user = bare, chat = -id,
/// channel = -100<id>).
fn peer_dialog_id(peer: &grammers_tl_types::enums::Peer) -> i64 {
    use grammers_tl_types::enums::Peer as P;
    match peer {
        P::User(u) => u.user_id,
        P::Chat(c) => -c.chat_id,
        P::Channel(c) => channel_dialog_id(c.channel_id),
    }
}

/// Telethon-style raw update dict for module raw handlers:
/// `{"__type__": "UpdateUserTyping", ...typed fields, "debug": ...}`.
/// Common variants get typed fields; the rest carry the Debug form so
/// nothing is silently dropped.
fn raw_update_json(raw: &grammers_tl_types::enums::Update) -> serde_json::Value {
    use grammers_tl_types::enums::Update as U;
    let debug = format!("{raw:?}");
    let type_name = match debug.split_once('(') {
        // `UserTyping(UpdateUserTyping { .. })` -> UpdateUserTyping
        Some((_, rest)) => rest
            .split([' ', '(', '{'])
            .next()
            .unwrap_or("Update")
            .to_string(),
        // unit variant `SavedGifs` -> UpdateSavedGifs
        None => format!("Update{debug}"),
    };
    let mut out = serde_json::json!({
        "__type__": type_name,
        "debug": debug.chars().take(2000).collect::<String>(),
    });
    let obj = out.as_object_mut().expect("json object");
    let mut put = |k: &str, v: serde_json::Value| {
        obj.insert(k.to_string(), v);
    };
    match raw {
        U::UserTyping(u) => {
            put("user_id", serde_json::json!(u.user_id));
            put("chat_id", serde_json::json!(u.user_id));
            put("sender_id", serde_json::json!(u.user_id));
            put("typing", serde_json::json!(true));
        }
        U::ChatUserTyping(u) => {
            put("chat_id", serde_json::json!(-u.chat_id));
            put("sender_id", serde_json::json!(peer_bare(&u.from_id)));
            put("typing", serde_json::json!(true));
        }
        U::ChannelUserTyping(u) => {
            put("chat_id", serde_json::json!(channel_dialog_id(u.channel_id)));
            put("channel_id", serde_json::json!(u.channel_id));
            put("sender_id", serde_json::json!(peer_bare(&u.from_id)));
            put("typing", serde_json::json!(true));
        }
        U::UserStatus(u) => {
            put("user_id", serde_json::json!(u.user_id));
            put("sender_id", serde_json::json!(u.user_id));
            put("status", serde_json::json!(format!("{:?}", u.status)));
        }
        U::UserName(u) => {
            put("user_id", serde_json::json!(u.user_id));
            put("first_name", serde_json::json!(u.first_name));
            put("last_name", serde_json::json!(u.last_name));
        }
        U::ReadHistoryInbox(u) => {
            put("chat_id", serde_json::json!(peer_dialog_id(&u.peer)));
            put("max_id", serde_json::json!(u.max_id));
            put("inbox", serde_json::json!(true));
            put("still_unread_count", serde_json::json!(u.still_unread_count));
        }
        U::ReadHistoryOutbox(u) => {
            put("chat_id", serde_json::json!(peer_dialog_id(&u.peer)));
            put("max_id", serde_json::json!(u.max_id));
            put("inbox", serde_json::json!(false));
        }
        U::ReadChannelInbox(u) => {
            put("chat_id", serde_json::json!(channel_dialog_id(u.channel_id)));
            put("channel_id", serde_json::json!(u.channel_id));
            put("max_id", serde_json::json!(u.max_id));
            put("inbox", serde_json::json!(true));
            put("still_unread_count", serde_json::json!(u.still_unread_count));
        }
        U::ReadChannelOutbox(u) => {
            put("chat_id", serde_json::json!(channel_dialog_id(u.channel_id)));
            put("channel_id", serde_json::json!(u.channel_id));
            put("max_id", serde_json::json!(u.max_id));
            put("inbox", serde_json::json!(false));
        }
        U::ChatParticipantAdd(u) => {
            put("chat_id", serde_json::json!(-u.chat_id));
            put("user_id", serde_json::json!(u.user_id));
            put("inviter_id", serde_json::json!(u.inviter_id));
            put("date", serde_json::json!(u.date));
        }
        U::ChatParticipantDelete(u) => {
            put("chat_id", serde_json::json!(-u.chat_id));
            put("user_id", serde_json::json!(u.user_id));
        }
        U::ChatParticipantAdmin(u) => {
            put("chat_id", serde_json::json!(-u.chat_id));
            put("user_id", serde_json::json!(u.user_id));
            put("is_admin", serde_json::json!(u.is_admin));
        }
        U::ChannelParticipant(u) => {
            put("chat_id", serde_json::json!(channel_dialog_id(u.channel_id)));
            put("channel_id", serde_json::json!(u.channel_id));
            put("user_id", serde_json::json!(u.user_id));
            put("actor_id", serde_json::json!(u.actor_id));
            put("date", serde_json::json!(u.date));
            put("joined", serde_json::json!(
                u.prev_participant.is_none() && u.new_participant.is_some()));
            put("left", serde_json::json!(u.new_participant.is_none()));
        }
        U::MessageReactions(u) => {
            put("chat_id", serde_json::json!(peer_dialog_id(&u.peer)));
            put("message_id", serde_json::json!(u.msg_id));
            put("reactions", serde_json::json!(format!("{:?}", u.reactions)));
        }
        U::PinnedMessages(u) => {
            put("chat_id", serde_json::json!(peer_dialog_id(&u.peer)));
            put("pinned", serde_json::json!(u.pinned));
            put("messages", serde_json::json!(u.messages));
        }
        U::PinnedChannelMessages(u) => {
            put("chat_id", serde_json::json!(channel_dialog_id(u.channel_id)));
            put("channel_id", serde_json::json!(u.channel_id));
            put("pinned", serde_json::json!(u.pinned));
            put("messages", serde_json::json!(u.messages));
        }
        U::DeleteScheduledMessages(u) => {
            put("chat_id", serde_json::json!(peer_dialog_id(&u.peer)));
            put("deleted_ids", serde_json::json!(u.messages));
        }
        U::PendingJoinRequests(u) => {
            put("chat_id", serde_json::json!(peer_dialog_id(&u.peer)));
            put("requests_pending", serde_json::json!(u.requests_pending));
            put("recent_requesters", serde_json::json!(u.recent_requesters));
        }
        U::BotChatInviteRequester(u) => {
            put("chat_id", serde_json::json!(peer_dialog_id(&u.peer)));
            put("user_id", serde_json::json!(u.user_id));
            put("sender_id", serde_json::json!(u.user_id));
            put("about", serde_json::json!(u.about));
            put("date", serde_json::json!(u.date));
        }
        U::MessagePollVote(u) => {
            put("chat_id", serde_json::json!(peer_dialog_id(&u.peer)));
            put("poll_id", serde_json::json!(u.poll_id));
            put("positions", serde_json::json!(u.positions));
        }
        _ => {}
    }
    out
}

/// Canonical module event type a raw TL update also maps to (the raw
/// block in the payload fans out to raw handlers in the sidecar, so
/// one `py.event` call covers both). `None` = raw only.
fn raw_event_type(raw: &grammers_tl_types::enums::Update) -> &'static str {
    use grammers_tl_types::enums::Update as U;
    match raw {
        U::ReadHistoryInbox(_)
        | U::ReadHistoryOutbox(_)
        | U::ReadChannelInbox(_)
        | U::ReadChannelOutbox(_) => "messageread",
        U::UserTyping(_)
        | U::ChatUserTyping(_)
        | U::ChannelUserTyping(_)
        | U::UserStatus(_)
        | U::UserName(_) => "userupdate",
        U::PendingJoinRequests(_) | U::BotChatInviteRequester(_) => "joinrequest",
        _ => "raw",
    }
}

/// After `setlang`/`reloadlang` (any path): push the now-current
/// language into the Python sidecar — langpack YAML reload, module
/// `self.strings` locales, `on_language_change` hooks. Hook outputs
/// render on the command message when one is given.
async fn sync_py_language(
    client: &Client,
    msg: Option<&Message>,
    st: &Arc<State>,
    fallback_chat_id: i64,
) {
    let Some(py) = &st.py else { return };
    let lang = st.cfg.lock().await.language.clone();
    std::env::set_var("RCUB_LANG", &lang);
    let outputs = py.set_language(&lang).await;
    if outputs.is_empty() {
        return;
    }
    match msg {
        Some(msg) => render_py_outputs(client, msg, st, outputs).await,
        None => {
            render_py_outputs_detached(client, st, outputs, fallback_chat_id).await
        }
    }
}

/// tester `.ping`: start emoji (config/dynamic), first-edit latency,
/// raw MTProto ping (N/A on error), diff/stats, custom_text
/// placeholders, banner/start_banner webpage media, error phase.
fn tester_config() -> Json {
    read_config_value().get("module_configs")
        .and_then(|m| m.get("tester"))
        .cloned().unwrap_or_else(|| json!({}))
}

fn resolve_ping_emoji(raw: &str) -> String {
    // tester start_emoji is always href premium form: plain
    // shortcuts, stored <tg-emoji>, <emoji document_id>, existing
    // href anchors and bare ids all normalize in one place
    // (system::tester_start_emoji_href), for the first edit, the
    // final text and the {start_emoji}/{dynamic_emoji} placeholders.
    system::tester_start_emoji_href(raw)
}
fn dynamic_ping_emojis(cfg: &Json) -> Option<(String, String)> {
    let raw = cfg.get("start_emoji_dynamically")?;
    let obj = match raw {
        Json::Object(_) => raw.clone(),
        Json::String(text) => serde_json::from_str(text).ok()?,
        _ => return None,
    };
    let low = obj.get("low_emoji").and_then(Json::as_str)?;
    let high = obj.get("high_emoji").and_then(Json::as_str)?;
    if low.is_empty() || high.is_empty() {
        return None;
    }
    Some((low.to_string(), high.to_string()))
}

fn py_float(v: f64) -> String {
    // Python round(v, 2) str(): 12.3 / 12.0
    let rounded = (v * 100.0).round() / 100.0;
    let mut text = format!("{rounded}");
    if !text.contains('.') && !text.contains('e') {
        text.push_str(".0");
    }
    text
}

/// Edit a message with webpage banner media (InputMediaWebPage,
/// optional) + invert_media, like tester/settings banner edits.
async fn edit_webpage(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    html: &str,
    url: &str,
    invert: bool,
) -> bool {
    let payload = json!({"webpage": {"url": url, "optional": true}});
    edit_media_payload(client, msg, st, html, &payload, invert).await
}

/// Edit a message attaching media from a build_input_media
/// payload (webpage / file_url / file_path) + invert_media.
async fn edit_media_payload(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    html: &str,
    payload: &Json,
    invert: bool,
) -> bool {
    let media = build_input_media(client, &st.ctx, payload).await.ok();
    if media.is_none() {
        return false;
    }
    let mut spec = spec_from_json(
        &json!({"html": html, "invert_media": invert}),
        st.ctx.premium(), None);
    spec.invert_media = invert;
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    match resolve_peer_ref(client, &st.ctx.session,
        &json!({"chat_id": chat_id})).await
    {
        Ok(peer_ref) => raw_edit(client, peer_ref, msg.id(), &spec, media,
                                 None, false).await.is_ok(),
        Err(_) => false,
    }
}

async fn ping_cmd(client: &Client, msg: &Message, st: &Arc<State>, lang: &str) {
    let cfg = tester_config();
    let get_b = |k: &str| cfg.get(k).and_then(Json::as_bool).unwrap_or(false);
    let get_s = |k: &str| cfg.get(k).and_then(Json::as_str)
        .unwrap_or("").to_string();
    let quote_media = get_b("quote_media");
    let invert_media = get_b("invert_media");
    let banner_url = get_s("banner_url");
    let start_banner_url = get_s("start_banner_url");
    let dynamic_on = get_b("start_emoji_dynamically_enabled");
    let start_emoji = if dynamic_on {
        match dynamic_ping_emojis(&cfg) {
            Some((low, _)) => resolve_ping_emoji(&low),
            None => resolve_ping_emoji(&get_s("start_emoji")),
        }
    } else {
        resolve_ping_emoji(&get_s("start_emoji"))
    };
    let error_text = format!("{} <b>{}</b>",
        tg("5431895003821513760", "❄️"),
        system::tester_str(lang, "error_logs"));
    let t0 = Instant::now();
    let started = if quote_media && !start_banner_url.is_empty() {
        edit_webpage(client, msg, st, &start_emoji, &start_banner_url,
                     invert_media).await
    } else if !start_banner_url.is_empty() {
        // file=<url>: webpage preview edit, same rendering.
        edit_webpage(client, msg, st, &start_emoji, &start_banner_url,
                     invert_media).await
    } else {
        edit(msg, &start_emoji).await
    };
    if !started {
        let _ = edit(msg, &error_text).await;
        return;
    }
    let ms = (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;
    let ping_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_nanos() & 0x7fff_ffff_ffff_ffff) as i64)
        .unwrap_or(1);
    let raw = {
        let t = Instant::now();
        match api_gate("Ping") {
            Err(_) => None,
            Ok(()) => match client.invoke(&grammers_tl_types::functions::Ping { ping_id }).await {
                Ok(_) => Some((t.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0),
                Err(_) => None,
            },
        }
    };
    // _update_ping_stats: prev/diff/previous_avg/avg/min/max/count.
    let (diff, prev, previous_avg, avg, min_p, max_p, count) = {
        let mut stats = st.ping_stats.lock().await;
        if stats.is_none() {
            if let Ok(text) = std::fs::read_to_string(".rcub_ping_stats.json") {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    let g = |k: &str| v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
                    *stats = Some((g("last"), g("count") as u64, g("sum"), g("min"), g("max")));
                }
            }
        }
        let (prev, previous_avg) = match *stats {
            Some((last, c, sum, _, _)) if c > 0 => {
                (Some(last), Some((sum / c as f64 * 100.0).round() / 100.0))
            }
            _ => (None, None),
        };
        let diff = match prev {
            Some(last) => {
                let d = ((ms - last) * 100.0).round() / 100.0;
                if d > 0.0 {
                    format!("+{}", py_float(d))
                } else if d < 0.0 {
                    py_float(d)
                } else {
                    "=0".to_string()
                }
            }
            None => "=0".to_string(),
        };
        let (count, sum, min, max) = match *stats {
            Some((_, c, s, mn, mx)) => (c + 1, s + ms, mn.min(ms), mx.max(ms)),
            None => (1, ms, ms, ms),
        };
        *stats = Some((ms, count, sum, min, max));
        let _ = std::fs::write(".rcub_ping_stats.json", serde_json::json!({
            "last": ms, "count": count, "sum": sum, "min": min, "max": max
        }).to_string());
        (diff, prev, previous_avg,
         (sum / count as f64 * 100.0).round() / 100.0,
         (min * 100.0).round() / 100.0,
         (max * 100.0).round() / 100.0,
         count)
    };
    let final_emoji = if dynamic_on {
        match dynamic_ping_emojis(&cfg) {
            Some((low, high)) => resolve_ping_emoji(
                if previous_avg.map(|a| ms > a).unwrap_or(false) {
                    &high
                } else {
                    &low
                }),
            None => resolve_ping_emoji(&get_s("start_emoji")),
        }
    } else {
        resolve_ping_emoji(&get_s("start_emoji"))
    };
    let s = st.start.elapsed().as_secs();
    let (ping_l, raw_l, up_l, ms_l, h_l, m_l, s_l) = match lang {
        "ru" | "rofl" => ("пинг", "сырой MTProto-пинг", "время работы", "мс", "ч", "м", "с"),
        "uk" => ("пінг", "сирий MTProto-пінг", "час роботи", "мс", "г", "хв", "с"),
        _ => ("ping", "raw ping", "uptime", "ms", "h", "m", "s"),
    };
    let up = if s >= 3600 { format!("{}{h_l} {}{m_l} {}{s_l}", s / 3600, s / 60 % 60, s % 60) }
        else if s >= 60 { format!("{}{m_l} {}{s_l}", s / 60, s % 60) }
        else { format!("{s}{s_l}") };
    let raw_text = raw.map(|r| format!("{} {ms_l}", py_float(r)))
        .unwrap_or_else(|| "N/A".into());
    let custom_text = get_s("custom_text");
    let text = if !custom_text.is_empty() {
        ping_custom_text(
            &custom_text, ms, &up, &diff, prev, avg, min_p, max_p, count,
            &raw_text, &final_emoji, st, lang, ms_l,
        )
    } else {
        format!(
            "<blockquote>{final_emoji} <b>{ping_l}:</b> {} {ms_l} ({diff})</blockquote>\n<blockquote>{final_emoji} <b>{raw_l}:</b> {raw_text}</blockquote>\n<blockquote>{final_emoji} <b>{up_l}:</b> {up}</blockquote>",
            py_float(ms)
        )
    };
    let done = if !banner_url.is_empty()
        && (quote_media || banner_url.starts_with("http"))
    {
        edit_webpage(client, msg, st, &text, &banner_url, invert_media).await
            || edit(msg, &text).await
    } else {
        edit(msg, &text).await
    };
    if !done {
        let _ = edit(msg, &error_text).await;
    }
}

/// _build_custom_text placeholders (tester.py data dict).
#[allow(clippy::too_many_arguments)]
fn ping_custom_text(
    custom: &str,
    ms: f64,
    uptime: &str,
    diff: &str,
    prev: Option<f64>,
    avg: f64,
    min_p: f64,
    max_p: f64,
    count: u64,
    raw_text: &str,
    final_emoji: &str,
    st: &Arc<State>,
    lang: &str,
    ms_l: &str,
) -> String {
    let (branch, sha) = git_branch_sha()
        .unwrap_or_else(|| ("main".into(), "unknown".into()));
    let (cpu, ram) = cpu_ram_sync();
    let user = std::env::var("USER").unwrap_or_else(|_| "Unknown".into());
    let hostname = std::fs::read_to_string("/etc/hostname")
        .map(|h| h.trim().to_string())
        .unwrap_or_else(|_| "Unknown".into());
    let prev_display = prev.map(|p| format!("{} {ms_l}", py_float(p)))
        .unwrap_or_else(|| "—".into());
    let timings = format!(
        "{} {ms_l} ({diff}) | raw {raw_text} | avg {} {ms_l} | min {} {ms_l} | max {} {ms_l}",
        py_float(ms), py_float(avg), py_float(min_p), py_float(max_p)
    );
    let now = chrono_now_parts(lang);
    let values: Vec<(&str, String)> = vec![
        ("ping_time", py_float(ms)),
        ("ping", py_float(ms)),
        ("raw_ping", raw_text.to_string()),
        ("dynamic_emoji", final_emoji.to_string()),
        ("start_emoji", final_emoji.to_string()),
        ("uptime", uptime.to_string()),
        ("prev_ping", prev_display),
        ("ping_diff", diff.to_string()),
        ("avg_ping", py_float(avg)),
        ("min_ping", py_float(min_p)),
        ("max_ping", py_float(max_p)),
        ("ping_count", count.to_string()),
        ("timings", timings),
        ("system_user", user.clone()),
        ("user", user),
        ("me", String::new()),
        ("hostname", hostname),
        ("cpu_usage", cpu.clone()),
        ("cpu", cpu),
        ("ram_usage", ram),
        ("branch", branch),
        ("commit_sha", sha.clone()),
        ("build", sha),
        ("version", VERSION.to_string()),
        ("platform", platform()),
        ("os", "Linux".into()),
        ("kernel", std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|v| v.trim().to_string()).unwrap_or_default()),
        ("upd", String::new()),
        ("now_date", now.0), ("now_time", now.1), ("now_day", now.2),
        ("now_month", now.3), ("now_month_name", now.4),
        ("now_year", now.5), ("now_weekday", now.6),
        ("now_hour", now.7), ("now_minute", now.8), ("now_second", now.9),
    ];
    let _ = st;
    let mut out = custom.to_string();
    for (key, value) in &values {
        out = out.replace(&format!("{{{key}}}"), value);
    }
    out
}

fn cpu_ram_sync() -> (String, String) {
    let ram = (|| {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let get = |key: &str| text.lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|n| n.parse::<f64>().ok());
        let total = get("MemTotal:")?;
        let avail = get("MemAvailable:")?;
        Some(format!("{:.1}%", (total - avail) / total * 100.0))
    })().unwrap_or_else(|| "N/A".into());
    ("N/A".into(), ram)
}

/// (date, time, day, month, month_name, year, weekday, hour, minute,
/// second) in local time via `date`, month/weekday names per tester.py.
fn chrono_now_parts(lang: &str)
    -> (String, String, String, String, String, String, String, String, String, String)
{
    let out = std::process::Command::new("date")
        .arg("+%d.%m.%Y|%H:%M:%S|%d|%m|%Y|%u|%H|%M|%S")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let parts: Vec<&str> = out.split('|').collect();
    let get = |i: usize| parts.get(i).copied().unwrap_or("").to_string();
    let month: usize = get(3).parse().unwrap_or(1);
    let weekday: usize = get(5).parse().unwrap_or(1);
    let month_names_ru = ["Января", "Февраля", "Марта", "Апреля", "Мая",
        "Июня", "Июля", "Августа", "Сентября", "Октября", "Ноября", "Декабря"];
    let month_names_en = ["January", "February", "March", "April", "May",
        "June", "July", "August", "September", "October", "November", "December"];
    let weekday_ru = ["Понедельник", "Вторник", "Среда", "Четверг",
        "Пятница", "Суббота", "Воскресенье"];
    let weekday_en = ["Monday", "Tuesday", "Wednesday", "Thursday",
        "Friday", "Saturday", "Sunday"];
    let ru = lang == "ru";
    (
        get(0), get(1), get(2), get(3),
        if ru { month_names_ru } else { month_names_en }
            [(month.max(1).min(12)) - 1].to_string(),
        get(4),
        if ru { weekday_ru } else { weekday_en }
            [(weekday.max(1).min(7)) - 1].to_string(),
        get(6), get(7), get(8),
    )
}

fn mcub_wordmark(owner_id: i64, premium: bool) -> String {
    if !premium {
        return "RCUB".into();
    }
    let (id, alt) = match owner_id {
        6020965582 => ("5469888215802482605", "Ⓜ️"),
        2037125547 => ("5467932472379480411", "Ⓜ️"),
        779572293 => ("5470163024989952512", "Ⓜ️"),
        8405520863 => ("5470170528297817805", "Ⓜ️"),
        855890735 => ("5470063433288290290", "Ⓜ️"),
        _ => ("5470015630302287916", "🕳"),
    };
    format!("{}{}{}{}", tg(id, alt), tg("5469945764069280010", "🔮"),
        tg("5469943045354984820", "🔮"), tg("5469879466954098867", "🔮"))
}

fn distro() -> (String, String) {
    let mut name = "Linux".to_string();
    if let Ok(text) = std::fs::read_to_string("/etc/os-release") {
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("PRETTY_NAME=") {
                name = v.trim_matches('"').to_string();
            }
        }
    }
    let lower = name.to_lowercase();
    let emoji = if lower.contains("arch") { tg("5361837567463399422", "🪩") }
        else if lower.contains("ubuntu") { tg("5470088387048266598", "🐉") }
        else if lower.contains("mint") { tg("6021351236240938822", "🚂") }
        else if lower.contains("fedora") { tg("5888894642400795884", "🛸") }
        else if lower.contains("centos") { tg("5938472510755444126", "🧪") }
        else { String::new() };
    (name, emoji)
}

fn platform() -> String {
    if std::env::var("TERMUX_VERSION").is_ok()
        || std::path::Path::new("/data/data/com.termux").exists()
    {
        format!("Termux {}", tg("5300999883996536855", "🌪️"))
    } else if std::fs::read_to_string("/proc/version")
        .map(|v| v.to_lowercase().contains("microsoft"))
        .unwrap_or(false)
    {
        format!("WSL {}", tg("5395325195542078574", "🍀"))
    } else {
        format!("VDS {}", tg("5471952986970267163", "🧩"))
    }
}

async fn cpu_ram() -> (String, String) {
    fn cpu_times() -> Option<(u64, u64)> {
        let text = std::fs::read_to_string("/proc/stat").ok()?;
        let line = text.lines().next()?;
        let nums: Vec<u64> = line.split_whitespace().skip(1)
            .filter_map(|n| n.parse().ok()).collect();
        if nums.len() < 5 { return None; }
        let idle = nums[3] + nums[4];
        Some((nums.iter().sum(), idle))
    }
    let cpu = match cpu_times() {
        Some((total1, idle1)) => {
            tokio::time::sleep(Duration::from_millis(100)).await;
            match cpu_times() {
                Some((total2, idle2)) if total2 > total1 => {
                    let busy = 1.0 - (idle2 - idle1) as f64 / (total2 - total1) as f64;
                    format!("{:.1}%", busy * 100.0)
                }
                _ => "N/A".into(),
            }
        }
        None => "N/A".into(),
    };
    let ram = (|| {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let get = |key: &str| text.lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|n| n.parse::<f64>().ok());
        let total = get("MemTotal:")?;
        let avail = get("MemAvailable:")?;
        Some(format!("{:.1}%", (total - avail) / total * 100.0))
    })().unwrap_or_else(|| "N/A".into());
    (cpu, ram)
}

fn git_branch_sha() -> Option<(String, String)> {
    let head = std::fs::read_to_string(".git/HEAD").ok()?;
    let branch = head.trim().strip_prefix("ref: refs/heads/")?.to_string();
    let sha = std::fs::read_to_string(format!(".git/refs/heads/{branch}"))
        .ok()?.trim().to_string();
    Some((branch, sha))
}


/// MCUB_info banner decision, exactly like the original
/// cmd_info: http(s) banner + info_quote_media -> webpage media
/// (InputMediaWebPage optional, text keeps the 4096 limit);
/// http(s) without quote -> photo uploaded from the URL;
/// existing local path -> photo file; a non-empty banner that
/// is neither URL nor existing file falls back to
/// img/info.png (kernel IMG_DIR) when that exists. The second
/// value is the effective banner for rich_files["banner_url"]
/// (original sets it whenever info_banner_url is non-empty).
#[derive(Debug, PartialEq)]
enum InfoBanner {
    WebPage(String),
    PhotoUrl(String),
    PhotoFile(String),
}

fn info_banner_plan(
    banner_url: &str,
    quote_media: bool,
    exists: impl Fn(&str) -> bool,
) -> (Option<InfoBanner>, String) {
    let banner_url = banner_url.trim();
    if banner_url.is_empty() {
        return (None, String::new());
    }
    if banner_url.starts_with("http://") || banner_url.starts_with("https://") {
        let banner = if quote_media {
            InfoBanner::WebPage(banner_url.to_string())
        } else {
            InfoBanner::PhotoUrl(banner_url.to_string())
        };
        return (Some(banner), banner_url.to_string());
    }
    if exists(banner_url) {
        return (
            Some(InfoBanner::PhotoFile(banner_url.to_string())),
            banner_url.to_string(),
        );
    }
    let default_banner = "img/info.png";
    if exists(default_banner) {
        return (
            Some(InfoBanner::PhotoFile(default_banner.to_string())),
            default_banner.to_string(),
        );
    }
    (None, banner_url.to_string())
}

/// Config bool that may be stored as JSON bool or as a string
/// ("true" from an imported MCUB config).
fn info_cfg_bool(cfg: &Json, key: &str) -> bool {
    match cfg.get(key) {
        Some(Json::Bool(b)) => *b,
        Some(Json::String(s)) => {
            matches!(s.trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "yes" | "on")
        }
        Some(Json::Number(n)) => n.as_i64().map(|v| v != 0).unwrap_or(false),
        _ => false,
    }
}

/// Rich-file entries for info_rich_mode: info_rich_files dict
/// plus banner_url, but only the ids the text actually
/// references (`<img src="tg://photo?id=banner_url"/>`), so an
/// unreferenced stale entry cannot fail the whole rich edit.
fn info_rich_file_entries(
    text: &str,
    rich_files: &Json,
    banner: &str,
) -> Vec<Json> {
    let mut entries = Vec::new();
    let Some(obj) = rich_files.as_object() else {
        return entries;
    };
    let mut all: Vec<(String, String)> = obj
        .iter()
        .filter_map(|(id, v)| v.as_str().map(|s| (id.clone(), s.to_string())))
        .collect();
    if !banner.trim().is_empty() {
        all.retain(|(id, _)| id != "banner_url");
        all.push(("banner_url".to_string(), banner.trim().to_string()));
    }
    for (id, source) in all {
        if !text.contains(&format!("id={id}")) {
            continue;
        }
        if source.starts_with("http://") || source.starts_with("https://") {
            entries.push(json!({"id": id, "file_url": source}));
        } else {
            entries.push(json!({"id": id, "file_path": source}));
        }
    }
    entries
}

/// MCUB_info `.info`: premium start edit, then the original 3-blockquote
/// card. Premium wordmark is used unconditionally in the fallback-symbol
/// form (grammers does not expose the account Premium flag here).
async fn info_cmd(client: &Client, msg: &Message, st: &Arc<State>, lang: &str) {
    // MCUB_info config (module_configs.MCUB_info): info_start_emoji /
    // info_custom_text with placeholders, like the original module.
    let info_cfg = read_config_value()
        .get("module_configs")
        .and_then(|m| m.get("MCUB_info").or_else(|| m.get("mcub_info")))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let start_emoji = info_cfg.get("info_start_emoji")
        .and_then(Json::as_str).map(str::trim).filter(|s| !s.is_empty())
        .map(|s| match s {
            "load" => tg("5469913852462242978", "🏓"),
            other => other.to_string(),
        })
        .unwrap_or_else(|| tg("5469913852462242978", "🏓"));
    let t0 = Instant::now();
    if !edit(msg, &start_emoji).await {
        let _ = edit(msg, &format!("{} <b>{}</b>", tg("5904692292324692386", "⚠️"),
            if lang == "ru" { "Ошибка, смотри логи" } else { "Error, see logs" })).await;
        return;
    }
    let ping_time = t0.elapsed().as_secs_f64() * 1000.0;
    let s = st.start.elapsed().as_secs();
    let uptime_str = if s >= 3600 { format!("{}h {}m {}s", s / 3600, s / 60 % 60, s % 60) }
        else if s >= 60 { format!("{}m {}s", s / 60, s % 60) }
        else { format!("{s}s") };
    let (distro_name, distro_emoji) = distro();
    let (cpu, ram) = cpu_ram().await;
    let branch_line = {
        let (branch, sha) = git_branch_sha()
            .unwrap_or_else(|| ("main".into(), "unknown".into()));
        let sha7: String = sha.chars().take(7).collect();
        if sha == "unknown" || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            format!("\n{}<b> Branch: {}#{}</b>",
                tg("4906943755644306322", "🌐"), esc(&branch), esc(&sha7))
        } else {
            format!("\n{}<b> Branch: {}</b><b><a href=\"https://github.com/emilyyessheis/RCUB/commit/{}\">#{}</a></b>",
                tg("4906943755644306322", "🌐"), esc(&branch), esc(&sha), esc(&sha7))
        }
    };
    let custom_text = info_cfg.get("info_custom_text")
        .and_then(Json::as_str).unwrap_or("").to_string();
    let text = if !custom_text.trim().is_empty() {
        let (branch, sha) = git_branch_sha()
            .unwrap_or_else(|| ("main".into(), String::new()));
        let mut out = custom_text.clone();
        for (key, value) in [
            ("kernel_version", VERSION.to_string()),
            ("version", VERSION.to_string()),
            ("core_name", "rust".to_string()),
            ("ping_time", py_float(ping_time)),
            ("ping", py_float(ping_time)),
            ("uptime_str", uptime_str.clone()),
            ("uptime", uptime_str.clone()),
            ("distro_name", distro_name.clone()),
            ("os", distro_name.clone()),
            ("distro_emoji", distro_emoji.clone()),
            ("platform_type", platform()),
            ("platform", platform()),
            ("cpu_usage", cpu.clone()),
            ("cpu", cpu.clone()),
            ("ram_usage", ram.clone()),
            ("update_needed", "False".to_string()),
            ("upd", "False".to_string()),
            ("branch", branch),
            ("commit_sha", sha.clone()),
            ("build", sha.chars().take(12).collect()),
            ("commit_url", if sha.is_empty()
                || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                String::new()
            } else {
                format!("https://github.com/emilyyessheis/RCUB/commit/{sha}")
            }),
            ("mcub_emoji", mcub_wordmark(st.owner_id(), st.ctx.premium())),
            ("user_id", st.owner_id().to_string()),
            ("prefix", read_config_value().get("command_prefix").and_then(Json::as_str).unwrap_or(".").to_string()),
            ("system_user", std::env::var("USER").unwrap_or_else(|_| "Unknown".into())),
            ("user", std::env::var("USER").unwrap_or_else(|_| "Unknown".into())),
            ("hostname", std::fs::read_to_string("/etc/hostname")
                .map(|h| h.trim().to_string()).unwrap_or_else(|_| "Unknown".into())),
            ("kernel", std::fs::read_to_string("/proc/sys/kernel/osrelease")
                .map(|v| v.trim().to_string()).unwrap_or_default()),
            ("me", String::new()),
            ("me_first_name", String::new()),
            ("me_username", String::new()),
        ] {
            out = out.replace(&format!("{{{key}}}"), &value);
        }
        let now = chrono_now_parts(lang);
        for (key, value) in [
            ("now_date", now.0), ("now_time", now.1), ("now_day", now.2),
            ("now_month", now.3), ("now_month_name", now.4),
            ("now_year", now.5), ("now_weekday", now.6),
            ("now_hour", now.7), ("now_minute", now.8), ("now_second", now.9),
        ] {
            out = out.replace(&format!("{{{key}}}"), &value);
        }
        out
    } else { format!(
        "<b>{}</b>\n<blockquote>{} <b>Version:</b> <code>{VERSION}</code>\n{} <b>Kernel:</b> <code>rust</code>\n{} <b>No update needed</b>{}</blockquote>\n\n<blockquote>{} <b>Ping:</b> <code>{} ms</code>\n{} <b>Uptime:</b> <code>{uptime_str}</code>\n{} <b>System:</b> {} {}\n{} <b>Platform:</b> <code>{}</code></blockquote>\n\n<blockquote>{} <b>CPU:</b> <i>~{cpu}</i>\n{} <b>RAM:</b> <i>~{ram}</i></blockquote>",
        mcub_wordmark(st.owner_id(), st.ctx.premium()),
        tg("5134201302888219205", "🌩️"), tg("5332534105114445343", "🧩"),
        tg("5445259009311391329", "🔮"), branch_line,
        tg("5289698618154955773", "📡"), py_float(ping_time), tg("5208536646932253772", "🧪"),
        tg("4904936030232117798", "🔬"), esc(&distro_name), distro_emoji,
        tg("5368513458469878442", "🧬"), platform(),
        tg("5406786135382845849", "🔷"), tg("5406792732452613826", "🔶"),
    ) };
    // Banner / quote / rich, like the original cmd_info (this
    // used to be a plain text edit, so info_banner_url never
    // showed at all).
    let banner_url = info_cfg.get("info_banner_url")
        .and_then(Json::as_str).unwrap_or("").to_string();
    let quote_media = info_cfg_bool(&info_cfg, "info_quote_media");
    let invert_media = info_cfg_bool(&info_cfg, "info_invert_media");
    let rich_mode = info_cfg_bool(&info_cfg, "info_rich_mode");
    let (banner, effective_banner) = info_banner_plan(
        &banner_url, quote_media,
        |path| std::path::Path::new(path).exists());
    if rich_mode {
        let rich_files = match info_cfg.get("info_rich_files") {
            Some(Json::Object(_)) => info_cfg["info_rich_files"].clone(),
            Some(Json::String(raw)) => {
                serde_json::from_str(raw).unwrap_or_else(|_| json!({}))
            }
            _ => json!({}),
        };
        let files = info_rich_file_entries(&text, &rich_files, &effective_banner);
        if rich_edit_msg_files(st, msg, &text, &files).await {
            return;
        }
        // Original: log + error edit, then fall through to the
        // banner/plain edit below.
        eprintln!(" [info] rich edit failed, falling back to banner/plain");
    }
    let shown = match &banner {
        Some(InfoBanner::WebPage(url)) => {
            edit_webpage(client, msg, st, &text, url, invert_media).await
        }
        Some(InfoBanner::PhotoUrl(url)) => {
            edit_media_payload(client, msg, st, &text,
                &json!({"file_url": url, "media_kind": "photo"}),
                invert_media).await
        }
        Some(InfoBanner::PhotoFile(path)) => {
            edit_media_payload(client, msg, st, &text,
                &json!({"file_path": path, "media_kind": "photo"}),
                invert_media).await
        }
        None => false,
    };
    if !shown && !edit(msg, &text).await {
        let _ = edit(msg, &format!("{} <b>{}</b>", tg("5904692292324692386", "⚠️"),
            if lang == "ru" { "Ошибка, смотри логи" } else { "Error, see logs" })).await;
    }
}

/// settings `.mcub`: banner webpage media (invert), version/commit,
/// Telethon line (grammers in RCUB), branch. Wordmark by Premium.
async fn mcub_cmd(client: &Client, msg: &Message, st: &Arc<State>) {
    let (branch, sha) = git_branch_sha().unwrap_or_else(|| ("main".into(), "unknown".into()));
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    let commit_part = if sha.bytes().all(|b| b.is_ascii_hexdigit()) && sha.len() >= 7 {
        format!("#<a href=\"https://github.com/emilyyessheis/RCUB/commit/{}\">{}</a>",
            esc(&sha), esc(&sha))
    } else {
        format!("#{}", esc(&sha))
    };
    let text = format!(
        "<blockquote>{} <code>{VERSION}</code> {}</blockquote>\n<blockquote>{} <strong>grammers</strong>: <code>0.12</code>\n{} <strong>Path to RCUB:</strong> <code>{}</code></blockquote>\n<blockquote>{} Branch <strong>{}</strong>!</blockquote>",
        mcub_wordmark(st.owner_id(), st.ctx.premium()), commit_part,
        tg("5397575638146110953", "🌎"), tg("5471950641918121951", "☃️"), esc(&exe),
        tg("5449918202718985124", "🌳"), esc(&branch),
    );
    let banner = "https://raw.githubusercontent.com/hairpin01/MCUB-fork/refs/heads/main/img/info.jpg";
    if !edit_webpage(client, msg, st, &text, banner, true).await {
        edit(msg, &text).await;
    }
}

/// settings `.mcubinfo`: premium 🔜 first edit, then the langpack
/// mcubinfo_html explainer verbatim (ru/en/uk).
async fn mcubinfo_cmd(msg: &Message, lang: &str) {
    edit(msg, &tg("5893368370530621889", "🔜")).await;
    let text = mcubinfo_text(lang);
    edit(msg, &text).await;
}

fn mcubinfo_text(lang: &str) -> String {
    let spark = tg("5472164874886846699", "✨");
    let star = tg("5435957248314579621", "⭐");
    let plus = tg("5226945370684140473", "➕");
    let minus = tg("5229113891081956317", "➖");
    let snow = tg("5471950641918121951", "☃️");
    match lang {
        "uk" => format!(
            "{spark} <b>Що таке юзербот?</b>\n\n<blockquote expandable>Це програма, яка працює через ваш особистий акаунт Telegram, використовуючи клієнтський API. На відміну від звичайних ботів (<code>Bot API</code>), юзербот має доступ до всіх функцій звичайного користувача — може надсилати повідомлення, управляти групами, автоматизувати дії та багато іншого.</blockquote>\n\n\n{star} <b>Переваги:</b> <blockquote expandable>{plus} <b>Повна автоматизація</b> — можна налаштувати автовідповіді, моніторинг чатів, управління каналами та групами\n\n{plus} <b>Необмежені можливості</b> — доступ до всіх функцій Telegram, включаючи ті, що недоступні звичайним ботам\n\n{plus} <b>Гнучкість та кастомізація</b> — можна писати власний код під будь-які задачі\n\n{plus} <b>Пряме підключення</b> — робота напряму з серверами Telegram без зайвих проміжних шарів.</blockquote>\n\n\n{snow} <b>Головні ризики та недоліки:</b>\n\n<blockquote expandable>{minus} <b>Блокування акаунту</b> — Telegram може заблокувати акаунт за підозрілу активність (спам, масові дії)\n\n{minus} <b>Відсутність офіційної підтримки</b> — User API не документовано офіційно, можливі нестабільності\n\n{minus} <b>Відповідальність на користувачі</b> — за дії юзербота, що порушують правила Telegram, відповідає власник акаунта\n\n{minus} <b>Ризик для основного акаунта</b> — рекомендується використовувати окремий акаунт для юзербота</blockquote>"
        ),
        "ru" | "rofl" => format!(
            "{spark} <b>Что такое юзербот?</b>\n\n<blockquote expandable>Это программа, которая работает через ваш личный аккаунт Telegram, используя клиентский API. В отличие от обычных ботов (<code>Bot API</code>), юзербот имеет доступ ко всем функциям обычного пользователя - может отправлять сообщения, управлять группами, автоматизировать действия и многое другое.</blockquote>\n\n\n{star} <b>Преимущества:</b> <blockquote expandable>{plus} <b>Полная автоматизация</b> - можно настроить автоответы, мониторинг чатов, управление каналами и группами\n\n{plus} <b>Неограниченные возможности</b> - доступ ко всем функциям Telegram, включая те, что недоступны обычным ботам\n\n{plus} <b>Гибкость и кастомизация</b> - можно писать собственный код под любые задачи\n\n{plus} <b>Прямое подключение</b> - работа напрямую с серверами Telegram без лишних промежуточных слоёв.</blockquote>\n\n\n{snow} <b>Главные риски и недостатки:</b>\n\n<blockquote expandable>{minus} <b>Блокировка аккаунта</b> - Telegram может заблокировать аккаунт за подозрительную активность (спам, массовые действия)\n\n{minus} <b>Отсутствие официальной поддержки</b> - User API не документирован официально, могут быть нестабильности\n\n{minus} <b>Ответственность на пользователе</b> - за действия юзербота, нарушающие правила Telegram, отвечает владелец аккаунта\n\n{minus} <b>Риск для основного аккаунта</b> - рекомендуется использовать отдельный аккаунт для юзербота</blockquote>"
        ),
        _ => format!(
            "{spark} <b>What is a userbot?</b>\n\n<blockquote expandable>This is a program that works through your personal Telegram account using the client API. Unlike regular bots (<code>Bot API</code>), a userbot has access to all the functions of a regular user - can send messages, manage groups, automate actions and much more.</blockquote>\n\n\n{star} <b>Advantages:</b> <blockquote expandable>{plus} <b>Full automation</b> - can set up auto-replies, chat monitoring, channel and group management\n\n{plus} <b>Unlimited capabilities</b> - access to all Telegram features, including those unavailable to regular bots\n\n{plus} <b>Flexibility and customization</b> - can write custom code for any tasks\n\n{plus} <b>Direct connection</b> - work directly with Telegram servers without unnecessary intermediate layers.</blockquote>\n\n\n{snow} <b>Main risks and disadvantages:</b>\n\n<blockquote expandable>{minus} <b>Account blocking</b> - Telegram may block an account for suspicious activity (spam, mass actions)\n\n{minus} <b>Lack of official support</b> - User API is not officially documented, may be unstable\n\n{minus} <b>User responsibility</b> - the account owner is responsible for the userbot's actions that violate Telegram rules\n\n{minus} <b>Risk to main account</b> - it is recommended to use a separate account for the userbot</blockquote>"
        ),
    }
}

/// (version, author, description) via loader metadata (header +
/// class attrs, original defaults ?.?.?/unknown/No description).
fn module_meta(source: &str, lang: &str) -> (String, String, String) {
    let meta = loader::module_metadata(source);
    (meta.version.clone(), meta.author.clone(), meta.description_for(lang))
}

/// loader ModuleConfig booleans (loader.py defaults all True;
/// _send_module_loaded reads show_banners with False fallback, but
/// on_load persists the True default, so True is the live default).
fn loader_cfg_bool(key: &str) -> bool {
    system::cfg_module_key_value("loader", key)
        .and_then(|v| v.as_bool()).unwrap_or(true)
}

/// _module_sources persistence (config.json "module_sources"):
/// module name -> {"url": ...}, for iload source_link + unlm caption.
fn module_source_url(name: &str) -> Option<String> {
    let cfg = read_config_value();
    let sources = cfg.get("module_sources")?;
    for (key, value) in sources.as_object()? {
        if key.eq_ignore_ascii_case(name) {
            return value.get("url").and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| value.as_str().map(|s| s.to_string()));
        }
    }
    None
}
fn store_module_source(name: &str, url: Option<&str>) {
    let mut cfg = read_config_value();
    if cfg.get("module_sources").is_none() {
        cfg["module_sources"] = json!({});
    }
    match url {
        Some(url) => {
            cfg["module_sources"][name] = json!({"url": url});
        }
        None => {
            if let Some(obj) = cfg["module_sources"].as_object_mut() {
                obj.remove(name);
            }
        }
    }
    let _ = write_config_value(&cfg);
}
fn source_link_text(url: &str) -> String {
    // Masked link; a non-https URL is shown as plain text, never
    // raw HTML (a query `&` or `<` in it broke the markup).
    if url.starts_with("https://") {
        format!("<blockquote>{} <a href=\"{}\">Source link</a></blockquote>",
            loader::emoji("link"), inline::escape_html_attr(url))
    } else {
        format!("<blockquote>{} Source link <code>{}</code></blockquote>",
            loader::emoji("link"), esc(url))
    }
}

/// Core loader/config/man names a user module cannot shadow;
/// every other installed-module command wins over system/builtin.
const PY_FIRST_RESERVED: &[&str] = &[
    "man", "help", "iman", "cfg", "config", "fcfg", "fconfig",
    "iload", "im", "loadmod", "lm", "dlm", "dlmod", "um",
    "unloadmod", "ulm", "unlm", "reload", "setprefix", "restart",
    "stop", "addalias", "delalias", "aliases", "iloadalias", "ila",
    "loadaliases", "la", "unla", "aliasload", "al", "sec",
    "addsudo", "unsudo", "addadmin", "unadmin", "id", "rules",
    "security", "tsec", "utsec", "sgroup",
    "log_setup", "log_bot", "set_inline_bot", "set_inline_token",
    "clearcache", "clearmodules", "cleardb", "api_protection",
    "addrepo", "delrepo", "loader", "modules", "modinfo",
];

fn source_commands(source: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |name: &str, out: &mut Vec<String>| {
        let name = name.trim().trim_start_matches(['.', '!', '?', '/'])
            .to_lowercase();
        if !name.is_empty()
            && name.chars().all(|c| c.is_alphanumeric() || c == '_')
            && !out.iter().any(|c| c == &name)
        {
            out.push(name);
        }
    };
    // Decorators, including multi-line: @command(\n "x", ...)
    for marker in ["@command(", "@bot_command(", "@guest_command(",
                   "@loader.command(", "@register.command(",
                   "@inline_handler(", "@loader.inline_handler("] {
        for chunk in source.split(marker).skip(1) {
            let head = chunk.trim_start();
            if let Some(quote) = head.chars().next()
                .filter(|q| *q == '"' || *q == '\'')
            {
                if let Some(end) = head[quote.len_utf8()..].find(quote) {
                    push(&head[quote.len_utf8()..quote.len_utf8() + end],
                         &mut out);
                }
            }
        }
    }
    for line in source.lines() {
        let line = line.trim();
        if line.starts_with('#') { continue; }
        if let Some(rest) = line.strip_prefix("async def ")
            .or_else(|| line.strip_prefix("def "))
        {
            if let Some(name) = rest.split('(').next() {
                let name = name.trim();
                if let Some(cmd) = name.strip_suffix("_cmd") {
                    if !cmd.is_empty() { push(cmd, &mut out); }
                } else if let Some(cmd) = name.strip_suffix("cmd") {
                    let cmd = cmd.trim_end_matches('_');
                    if !cmd.is_empty() && !name.starts_with('_') {
                        push(cmd, &mut out);
                    }
                }
            }
        }
    }
    out
}

/// Commands the sidecar registry actually holds for this module file
/// (by stem or instance name), never a source-text guess.
fn installed_commands(st: &State, stem: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(py) = &st.py {
        for m in py.command_meta() {
            if (m.stem.eq_ignore_ascii_case(stem)
                || m.module.eq_ignore_ascii_case(stem))
                && !out.iter().any(|c| c.eq_ignore_ascii_case(&m.name))
            {
                out.push(m.name);
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
enum InstallFailure {
    Failed(String),
    ConflictSystem(String),
    ConflictUser(String, String),
}
impl InstallFailure {
    fn message(&self) -> String {
        match self {
            InstallFailure::Failed(e) => e.clone(),
            InstallFailure::ConflictSystem(cmd) => {
                format!("command {cmd} is a system command")
            }
            InstallFailure::ConflictUser(cmd, owner) => {
                format!("command {cmd} is owned by {owner}")
            }
        }
    }
    fn render(&self, log: &loader::InstallLog, prefix: &str, alt: bool)
        -> String
    {
        match self {
            InstallFailure::Failed(_) => log.failed_text(),
            InstallFailure::ConflictSystem(cmd) => {
                log.conflict_text(true, alt, prefix, cmd, "")
            }
            InstallFailure::ConflictUser(cmd, owner) => {
                log.conflict_text(false, alt, prefix, cmd, owner)
            }
        }
    }
}

/// Honest install check after reload: the module instance/commands
/// for this stem must exist (empty/HTML/SelfUnload/skipped stem is a
/// failure), load errors attributed to this file (even repeats of a
/// previous identical error), and declared commands must not be
/// owned by another module or shadow a reserved system command.
fn install_failure(
    st: &State,
    stem: &str,
    source: &str,
    before_errors: &[String],
) -> Option<InstallFailure> {
    let Some(py) = &st.py else {
        return Some(InstallFailure::Failed(
            "Python sidecar is not running".to_string()));
    };
    let file_marker = format!("{stem}.py");
    // Only errors attributed to this file fail the install: a
    // broken helper/other module in modules_loaded must not roll
    // back an unrelated complex module being installed.
    let _ = before_errors;
    let new_errors: Vec<String> = py.load_errors().into_iter()
        .filter(|error| error.starts_with(&file_marker)
            || error.contains(&format!("{file_marker}:")))
        .collect();
    let registered = py.module_meta().iter()
            .any(|m| m.stem.eq_ignore_ascii_case(stem))
        || py.command_meta().iter().any(|m| {
            m.stem.eq_ignore_ascii_case(stem)
                || m.module.eq_ignore_ascii_case(stem)
        })
        || py.modules().iter().any(|m| m.eq_ignore_ascii_case(stem));
    if !new_errors.is_empty() && !registered {
        return Some(InstallFailure::Failed(new_errors.join("\n")));
    }
    if !new_errors.is_empty() {
        // Lifecycle (client_ready/on_load) failed but the module
        // registered its commands: keep it installed, the error
        // stays in load_errors/log instead of rolling back a
        // working complex module.
        eprintln!("[iload] {stem} registered with errors: {}",
                  new_errors.join("; "));
    }
    let declared = source_commands(source);
    for cmd in &declared {
        if PY_FIRST_RESERVED.contains(&cmd.as_str())
            || system::SYSTEM_COMMANDS.contains(&cmd.as_str())
        {
            return Some(InstallFailure::ConflictSystem(cmd.clone()));
        }
    }
    let meta = py.command_meta();
    for cmd in &declared {
        if let Some(owner) = meta.iter()
            .find(|m| m.name.eq_ignore_ascii_case(cmd)
                && m.channel != "inline")
            .filter(|m| !m.stem.eq_ignore_ascii_case(stem)
                && !m.module.eq_ignore_ascii_case(stem))
        {
            if system::SYSTEM_MODULES.iter()
                .any(|s| s.eq_ignore_ascii_case(&owner.module))
            {
                return Some(InstallFailure::ConflictSystem(cmd.clone()));
            }
            return Some(InstallFailure::ConflictUser(
                cmd.clone(), owner.module.clone()));
        }
    }
    let has_instance = py.module_meta().iter()
        .any(|m| m.stem.eq_ignore_ascii_case(stem));
    let has_commands = meta.iter()
        .any(|m| m.stem.eq_ignore_ascii_case(stem)
            || m.module.eq_ignore_ascii_case(stem));
    let has_module = py.modules().iter()
        .any(|m| m.eq_ignore_ascii_case(stem));
    if !has_instance && !has_commands && !has_module {
        return Some(InstallFailure::Failed(format!(
            "module {stem} did not register (no instance or commands)")));
    }
    None
}

/// (name, description, aliases, channel) for a just-loaded module,
/// original order: command -> guest/bot -> inline. Docs from sidecar
/// meta, then @command decorator docs in source (metadata fallback).
fn commands_with_docs(
    st: &State,
    stem: &str,
    source: &str,
    lang: &str,
) -> Vec<(String, String, Vec<String>, String)> {
    let meta = st.py.as_ref().map(|py| py.command_meta()).unwrap_or_default();
    let source_docs = loader::module_metadata(source).command_docs;
    let mut out: Vec<(String, String, Vec<String>, String)> = Vec::new();
    for channel_group in [&["command"][..], &["guest", "bot"][..],
                          &["inline"][..]] {
        for m in &meta {
            if !channel_group.contains(&m.channel.as_str()) {
                continue;
            }
            if !(m.module.eq_ignore_ascii_case(stem)
                || m.stem.eq_ignore_ascii_case(stem))
            {
                continue;
            }
            if out.iter().any(|(n, _, _, c)| {
                n.eq_ignore_ascii_case(&m.name) && c == &m.channel
            }) {
                continue;
            }
            let base = lang.split('-').next().unwrap_or(lang);
            let mut doc = match base {
                "ru" | "rofl" if !m.doc_ru.is_empty() => m.doc_ru.clone(),
                "uk" if !m.doc_ru.is_empty() => m.doc_ru.clone(),
                _ if !m.doc_en.is_empty() => m.doc_en.clone(),
                _ if !m.doc.is_empty() => m.doc.clone(),
                _ => m.doc_ru.clone(),
            };
            if doc.trim().is_empty() {
                if let Some((_, d)) = source_docs.iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(&m.name))
                {
                    doc = d.clone();
                }
            }
            out.push((m.name.clone(), doc, m.aliases.clone(),
                      m.channel.clone()));
        }
    }
    out
}

/// _build_commands_list: each line ends with \n; guest/inline without
/// a description get no dash; guest aliases are @bot form.
fn build_commands_list(
    commands: &[(String, String, Vec<String>, String)],
    prefix: &str,
    lang: &str,
    bot: &str,
    log: Option<&mut loader::InstallLog>,
) -> String {
    let mut out = String::new();
    let regular = commands.iter().filter(|c| c.3 == "command").count();
    let guest = commands.iter()
        .filter(|c| c.3 == "guest" || c.3 == "bot").count();
    if let Some(log) = log {
        if regular > 0 {
            log.add_key("log_commands_found",
                        &[("count", &regular.to_string())]);
        }
        if guest > 0 {
            log.add_key("log_guest_commands_found",
                        &[("count", &guest.to_string())]);
        }
    }
    for (cmd, doc, aliases, channel) in commands {
        if channel == "command" {
            let desc = if doc.trim().is_empty() {
                loader::loader_str(lang, "no_cmd_desc", &[])
            } else {
                // Doc may carry href premium emoji / safe tags;
                // anything else (e.g. `<args>`) stays visible text.
                inline::patch_module_rich_html(&esc(doc), true)
            };
            let mut line = loader::loader_str(lang, "command_line", &[
                ("prefix", &esc(prefix)), ("cmd", &esc(cmd)), ("desc", &desc),
            ]);
            if !aliases.is_empty() {
                let alias_text = aliases.iter()
                    .map(|a| format!("<code>{}{}</code>", esc(prefix), esc(a)))
                    .collect::<Vec<_>>().join(", ");
                line += &loader::loader_str(lang, "aliases_text",
                                            &[("alias_text", &alias_text)]);
            }
            out += &line;
            out.push('\n');
        } else {
            // guest / bot / inline: @bot cmd
            let mut line = format!("{} <code>@{} {}</code>",
                loader::emoji("bot"), esc(bot), esc(cmd));
            if !doc.trim().is_empty() {
                line += &format!(" - <b>{}</b>",
                    inline::patch_module_rich_html(&esc(doc), true));
            }
            if channel != "inline" && !aliases.is_empty() {
                let alias_text = aliases.iter()
                    .map(|a| format!("<code>@{} {}</code>", esc(bot), esc(a)))
                    .collect::<Vec<_>>().join(", ");
                line += &loader::loader_str(lang, "aliases_text",
                                            &[("alias_text", &alias_text)]);
            }
            out += &line;
            out.push('\n');
        }
    }
    out
}

struct LoadedText {
    text: String,
    banner: Option<String>,
    display_name: String,
}

/// _send_module_loaded text: langpack module_loaded template, random
/// kaomoji, raw metadata (href/tg-emoji in description/author/docs
/// render like the original), type/config blocks, source_link.
fn module_loaded_text(
    st: &State,
    stem: &str,
    source: &str,
    prefix: &str,
    lang: &str,
    commands: &[(String, String, Vec<String>, String)],
    bot: &str,
    source_link: &str,
    log: Option<&mut loader::InstallLog>,
) -> LoadedText {
    let mut meta = loader::module_metadata(source);
    // Enrich from the live instance (class attrs already read there):
    // sidecar wins when it has a real value, header fills defaults.
    let mut display = meta.display_name(stem).to_string();
    if let Some(py) = &st.py {
        if let Some(live) = py.module_meta().into_iter()
            .find(|m| m.stem.eq_ignore_ascii_case(stem))
        {
            if !live.name.is_empty() {
                display = live.name.clone();
            }
            if !live.version.is_empty() && live.version != "0.0.0" {
                meta.version = live.version;
            }
            if !live.author.is_empty() && live.author != "unknown" {
                meta.author = live.author;
            }
            if !live.description.is_empty()
                && meta.description == "No description"
            {
                meta.description = live.description;
                meta.description_i18n = vec![];
            }
            if meta.banner.is_none() && !live.banner.is_empty() {
                meta.banner = Some(live.banner);
            }
        }
    }
    let commands_list = build_commands_list(commands, prefix, lang, bot, log);
    let description = inline::patch_module_rich_html(
        &esc(&meta.description_for(lang)), true);
    let author = inline::patch_module_rich_html(&esc(&meta.author), true);
    let mut text = loader::strip_empty_meta(
        &loader::loader_str(lang, "module_loaded", &[
            ("module_name", &esc(&display)),
            ("version", &esc(&meta.version)),
            ("emoji", loader::random_kaomoji()),
            ("description", &description),
            ("commands_list", &commands_list),
            ("author", &author),
            ("source_link", source_link),
        ]),
        &meta.version, &meta.author);
    // module_type / module_config blocks (man.py texts via langpack).
    let framework = loader::detect_framework(source);
    let type_text = if framework != "mcub" {
        let name = match framework {
            "hotaru" => "Hotaru", "ataraxia" => "Ataraxia",
            "elys" => "Elys", "pixelazer" => "Pixelazer",
            "tetko" => "TETKO",
            "heroku" => "Heroku", "dragon" => "Dragon",
            _ => "Hikka",
        };
        if lang.starts_with("ru") || lang.starts_with("uk") {
            format!("Модуль {name}, работает через {name} compat")
        } else {
            format!("{name} module, runs via {name} compat")
        }
    } else if loader::is_hikka_source(source) {
        loader::loader_section_str(lang, "type_module",
                                   "module_type_hikka", &[])
    } else {
        let style_key = if meta.is_class_style {
            "module_style_class"
        } else {
            "module_style_kernel"
        };
        let style = loader::loader_section_str(
            lang, "type_module", style_key, &[]);
        loader::loader_section_str(lang, "type_module",
                                   "module_type_native",
                                   &[("style", &style)])
    };
    if !type_text.is_empty() && type_text != "module_type_native"
        && type_text != "module_type_hikka"
    {
        text += &format!("\n<blockquote>{} <i>{}</i></blockquote>",
            loader::emoji("lib"), esc(&type_text));
    }
    let config_count = system::cfg_module_keys_list(&display).len()
        .max(system::cfg_module_keys_list(stem).len());
    if config_count > 0 {
        let config_text = loader::loader_section_str(
            lang, "type_module", "module_config_info",
            &[("count", &config_count.to_string())]);
        if config_text != "module_config_info" {
            text += &format!("\n<blockquote>{} <i>{}</i></blockquote>",
                loader::emoji("lib"), esc(&config_text));
        }
    }
    let banner = meta.banner.filter(|b| {
        loader_cfg_bool("loader_show_banners")
            && (b.starts_with("https://") || b.starts_with("http://"))
    });
    LoadedText {
        text: loader::truncate_html(&text, 4000),
        banner,
        display_name: display,
    }
}

/// One user module identity: file stem + instance/display names.
#[derive(Debug, Clone)]
struct ModuleEntry {
    stem: String,
    names: Vec<String>,
    file: Option<PathBuf>,
}
fn module_entries(st: &State) -> Vec<ModuleEntry> {
    let dir = modules_dir();
    let mut entries: Vec<ModuleEntry> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(stem) = name.strip_suffix(".py") {
                if stem.eq_ignore_ascii_case("HotaruMCUB")
                    || stem.starts_with(['_', '.'])
                {
                    continue;
                }
                entries.push(ModuleEntry {
                    stem: stem.to_string(),
                    names: vec![stem.to_string()],
                    file: Some(entry.path()),
                });
            }
        }
    }
    if let Some(py) = &st.py {
        for m in py.module_meta() {
            if let Some(entry) = entries.iter_mut()
                .find(|e| e.stem.eq_ignore_ascii_case(&m.stem))
            {
                if !m.name.is_empty()
                    && !entry.names.iter()
                        .any(|n| n.eq_ignore_ascii_case(&m.name))
                {
                    entry.names.push(m.name);
                }
            } else if !m.stem.is_empty() {
                entries.push(ModuleEntry {
                    stem: m.stem.clone(),
                    names: vec![m.stem, m.name],
                    file: None,
                });
            }
        }
        for m in py.command_meta() {
            // Hotaru display modules: stem == display, no .py file.
            if m.module.is_empty() || m.module == "loader" {
                continue;
            }
            if !entries.iter().any(|e| {
                e.stem.eq_ignore_ascii_case(&m.stem)
                    || e.names.iter().any(|n| n.eq_ignore_ascii_case(&m.module))
            }) {
                entries.push(ModuleEntry {
                    stem: m.stem.clone(),
                    names: vec![m.stem, m.module],
                    file: None,
                });
            }
        }
    }
    entries
}
enum ResolveModule {
    Found(ModuleEntry),
    NotFound,
    Ambiguous(Vec<String>),
}
fn resolve_module_entry(st: &State, arg: &str) -> ResolveModule {
    let arg = arg.trim().trim_end_matches(".py");
    let matches: Vec<ModuleEntry> = module_entries(st).into_iter()
        .filter(|e| e.stem.eq_ignore_ascii_case(arg)
            || e.names.iter().any(|n| n.eq_ignore_ascii_case(arg)))
        .collect();
    match matches.len() {
        0 => ResolveModule::NotFound,
        1 => ResolveModule::Found(matches.into_iter().next().unwrap()),
        _ => ResolveModule::Ambiguous(
            matches.iter().map(|e| e.stem.clone()).collect()),
    }
}

struct InstallOutcome {
    text: String,
    banner: Option<String>,
    stem: String,
    display_name: String,
}

/// Shared install core for iload/dlm/catalog: canonical name, system
/// protection, atomic write, deps progress, reload, honest failure,
/// full rollback (file + old alias file + reload) on any failure.
/// Caller holds install_lock and has already logged download steps.
#[allow(clippy::too_many_arguments)]
async fn install_module_source(
    st: &Arc<State>,
    stem_hint: &str,
    source_bytes: &[u8],
    prefix: &str,
    lang: &str,
    log: &mut loader::InstallLog,
    source_url: Option<&str>,
    progress: Option<&Message>,
    alt_conflict: bool,
) -> Result<InstallOutcome, String> {
    let source = String::from_utf8_lossy(source_bytes).to_string();
    if source_bytes.len() > loader::MAX_MODULE_BYTES {
        log.add_key("log_critical", &[("error", "module file too large")]);
        return Err(log.failed_text());
    }
    log.add_key("log_getting_metadata", &[]);
    let meta = loader::module_metadata(&source);
    if meta.author != "unknown" {
        log.add_key("log_author", &[("author", &meta.author)]);
    }
    if meta.version != "?.?.?" {
        log.add_key("log_version", &[("version", &meta.version)]);
    }
    log.add_key("log_description",
                &[("description", &meta.description_for(lang))]);
    // Canonical name (# name: / class name) wins over file name.
    let canonical = meta.name.clone()
        .filter(|n| loader::valid_stem(n));
    if let Some(name) = &meta.name {
        if system::SYSTEM_MODULES.iter()
            .any(|m| m.eq_ignore_ascii_case(name))
            && loader_cfg_bool("loader_protect_system")
        {
            return Err(loader::loader_str(
                lang, "system_module_install_attempt",
                &[("module_name", name)]));
        }
        if canonical.is_none() {
            log.add(&format!(
                "[iload] canonical name {name:?} is not a valid module name"));
        }
    }
    let stem = canonical.clone().unwrap_or_else(|| stem_hint.to_string());
    if !loader::valid_stem(&stem) {
        log.add_key("log_critical",
                    &[("error", &format!("invalid module name {stem}"))]);
        return Err(log.failed_text());
    }
    if system::SYSTEM_MODULES.iter().any(|m| m.eq_ignore_ascii_case(&stem))
        && loader_cfg_bool("loader_protect_system")
    {
        return Err(loader::loader_str(
            lang, "system_module_install_attempt",
            &[("module_name", &stem)]));
    }
    if loader::is_hikka_source(&source)
        && !loader_cfg_bool("loader_allow_hikka_modules")
    {
        log.add_key("log_hikka_detected", &[]);
        return Err(loader::loader_str(lang, "hikka_disabled", &[]));
    }
    let dir = ensure_modules_dir();
    if let Some(dup) = loader::case_duplicate(&dir, &stem) {
        log.add_key("log_critical", &[("error", &format!(
            "case-duplicate module file {dup}.py already exists"))]);
        return Err(log.failed_text());
    }
    let dest = dir.join(format!("{stem}.py"));
    let backup = std::fs::read(&dest).ok();
    let is_update = backup.is_some()
        || module_entries(st).iter().any(|e| {
            e.stem.eq_ignore_ascii_case(&stem)
                || e.names.iter().any(|n| n.eq_ignore_ascii_case(&stem))
        });
    let old_version = backup.as_ref()
        .map(|b| loader::module_metadata(
            &String::from_utf8_lossy(b)).version);
    // Old alias file: same instance under a different stem.
    let alias_entry = module_entries(st).into_iter().find(|e| {
        !e.stem.eq_ignore_ascii_case(&stem)
            && e.names.iter().any(|n| n.eq_ignore_ascii_case(&stem))
            && e.file.is_some()
    });
    let alias_backup = alias_entry.as_ref()
        .and_then(|e| e.file.as_ref())
        .and_then(|f| std::fs::read(f).ok());
    // Progress: starting_install (installing/updating/updating_version)
    if let Some(msg) = progress {
        let action = if is_update {
            match &old_version {
                Some(old) if *old != meta.version => loader::loader_str(
                    lang, "updating_version",
                    &[("old_version", old),
                      ("new_version", &meta.version)]),
                _ => loader::loader_str(lang, "updating", &[]),
            }
        } else {
            loader::loader_str(lang, "installing",
                               &[("test", &loader::emoji("loading"))])
        };
        edit(msg, &loader::loader_str(lang, "starting_install",
                                      &[("action", &action)])).await;
    }
    let dependencies = loader::parse_requires(&source);
    if !dependencies.is_empty() {
        log.add_key("log_deps_found",
                    &[("deps", &dependencies.join(", "))]);
        if let Some(msg) = progress {
            let deps_list = dependencies.iter()
                .map(|d| format!("{} {d}", loader::emoji("lib")))
                .collect::<Vec<_>>().join("\n");
            edit(msg, &loader::loader_str(lang, "installing_deps",
                                          &[("deps_list", &deps_list)]))
                .await;
        }
    }
    if is_update {
        log.add_key("log_removing_old", &[("module_name", &stem)]);
    }
    log.add_key("log_saving_file",
                &[("file_path", &dest.to_string_lossy())]);
    let temp = match loader::write_temp_module(&dir, &stem, source_bytes) {
        Ok(t) => t,
        Err(e) => {
            log.add_key("log_critical", &[("error", &e)]);
            return Err(log.failed_text());
        }
    };
    if let Err(e) = loader::atomic_replace(&temp, &dest) {
        let _ = std::fs::remove_file(&temp);
        log.add_key("log_critical", &[("error", &e)]);
        return Err(log.failed_text());
    }
    if let Some(entry) = &alias_entry {
        if let Some(file) = &entry.file {
            let _ = std::fs::remove_file(file);
            log.add(&format!("[iload] moved file: {:?} → {:?}",
                             file.file_name().unwrap_or_default(),
                             dest.file_name().unwrap_or_default()));
        }
    }
    let before_errors: Vec<String> = st.py.as_ref()
        .map(|py| py.load_errors()).unwrap_or_default();
    log.add_key("log_loading_to_kernel", &[]);
    if loader::is_hikka_source(&source) {
        log.add_key("log_hikka_detected", &[]);
    }
    let mut failure: Option<InstallFailure> = None;
    match &st.py {
        Some(py) => match py.reload().await {
            Ok(_) => {
                failure = install_failure(st, &stem, &source,
                                          &before_errors);
            }
            Err(e) => failure = Some(InstallFailure::Failed(e)),
        },
        None => failure = Some(InstallFailure::Failed(
            "Python sidecar is not running".into())),
    }
    if let Some(fail) = failure {
        match &fail {
            InstallFailure::ConflictSystem(_)
            | InstallFailure::ConflictUser(_, _) => {
                log.add_key("log_conflict",
                            &[("error", &fail.message())]);
            }
            InstallFailure::Failed(e) => {
                log.add_key("log_install_error", &[("error", e)]);
            }
        }
        let text = fail.render(log, prefix, alt_conflict);
        // Roll back dest + alias file, then reload the old state.
        loader::restore_module_file(&dir, &stem, &dest,
                                    backup.as_deref());
        if let (Some(entry), Some(bytes)) = (&alias_entry, &alias_backup) {
            if let Some(file) = &entry.file {
                loader::restore_module_file(&dir, &entry.stem, file,
                                            Some(bytes));
            }
        }
        if let Some(py) = &st.py {
            let _ = py.reload().await;
        }
        sync_man_meta(st);
        return Err(text);
    }
    log.add_key("log_module_loaded_kernel", &[]);
    sync_man_meta(st);
    let commands = commands_with_docs(st, &stem, &source, lang);
    let source_link = match source_url {
        Some(url) => {
            store_module_source(&stem, Some(url));
            source_link_text(url)
        }
        None => module_source_url(&stem)
            .map(|url| source_link_text(&url)).unwrap_or_default(),
    };
    let loaded = module_loaded_text(
        st, &stem, &source, prefix, lang, &commands,
        st.inline_shared.bot_username().as_deref().unwrap_or("bot"),
        &source_link, Some(log));
    if loaded.display_name != stem {
        if let Some(url) = source_url {
            store_module_source(&loaded.display_name, Some(url));
        }
    }
    Ok(InstallOutcome {
        text: loaded.text,
        banner: loaded.banner,
        stem,
        display_name: loaded.display_name,
    })
}



/// um -f: delete module config (config.json module_configs) and
/// sidecar db/config/installed entries for every identity name.
fn wipe_module_data(names: &[String]) {
    let mut cfg = read_config_value();
    if let Some(obj) = cfg.get_mut("module_configs")
        .and_then(|v| v.as_object_mut())
    {
        obj.retain(|k, _| !names.iter().any(|n| n.eq_ignore_ascii_case(k)));
    }
    let _ = write_config_value(&cfg);
    let db_path = system::rcub_db_path();
    if let Ok(text) = std::fs::read_to_string(&db_path) {
        if let Ok(mut db) = serde_json::from_str::<Json>(&text) {
            for section in ["config", "db"] {
                if let Some(obj) = db.get_mut(section)
                    .and_then(|v| v.as_object_mut())
                {
                    obj.retain(|k, _| {
                        !names.iter().any(|n| n.eq_ignore_ascii_case(k))
                    });
                }
            }
            if let Some(installed) = db.get_mut("installed")
                .and_then(|v| v.as_array_mut())
            {
                installed.retain(|v| {
                    v.as_str().map(|s| {
                        !names.iter().any(|n| n.eq_ignore_ascii_case(s))
                    }).unwrap_or(true)
                });
            }
            if let Ok(text) = serde_json::to_string_pretty(&db) {
                let _ = std::fs::write(&db_path, text);
            }
        }
    }
}

/// loader `.iload` (+im/loadmod/lm): reply .py / URL -> install core
/// with the original Install Log, progress and final design.
async fn iload_cmd(client: &Client, msg: &Message, st: &Arc<State>, args: &str, prefix: &str, lang: &str) {
    let arg = args.trim();
    let lower_arg = arg.to_lowercase();
    if lower_arg.starts_with("https://") || lower_arg.starts_with("http://") {
        let clean = lower_arg.split(['?', '#']).next().unwrap_or(&lower_arg);
        let cmd = if clean.ends_with(".hbk") { Some("hbackup") }
            else if loader::is_archive_url(arg)
                || clean.ends_with(".hmod") || clean.ends_with(".hkernel")
            { Some("ld") }
            else { None };
        if let Some(cmd) = cmd {
            if let Some(py) = &st.py {
                let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
                if let Some(outputs) = py.hotaru_compat(
                    cmd, arg, &format!("{prefix}im {arg}"), chat_id,
                    st.owner_id(), msg.id() as i64, message_json(msg)).await {
                    render_py_outputs(client, msg, st, outputs).await;
                    py.refresh_meta().await;
                    sync_man_meta(st);
                    return;
                }
            }
            edit(msg, &format!("{} <b>Hotaru compat is not loaded</b>",
                tg("5370843963559254781", "😖"))).await;
            return;
        }
        if clean.ends_with(".py") {
            let stem = loader::stem_from_url(arg);
            let outcome = dlm_install_url(
                st, arg, &stem, prefix, lang, Some(msg)).await;
            edit_install_outcome(client, msg, st, &outcome).await;
            return;
        }
        edit(msg, &format!("{} <b>{}</b> <code>{prefix}dlm {}</code>",
            tg("5409235172979672859", "⚠️"),
            if lang == "ru" { "Для .py по ссылке:" } else { "For .py by URL:" },
            esc(arg))).await;
        return;
    }
    let reply_to_py = loader::loader_str(lang, "reply_to_py", &[]);
    if msg.reply_to_message_id().is_none() {
        edit(msg, &reply_to_py).await;
        return;
    }
    let reply = match msg.get_reply().await {
        Ok(Some(r)) => r,
        _ => {
            edit(msg, &reply_to_py).await;
            return;
        }
    };
    let (file_name, file_size) = match reply.media() {
        Some(grammers_client::media::Media::Document(doc)) => {
            (doc.name().map(|n| n.to_string()), doc.size().unwrap_or(0))
        }
        _ => (None, 0),
    };
    let Some(file_name) = file_name.filter(|n| !n.trim().is_empty()) else {
        edit(msg, &reply_to_py).await;
        return;
    };
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    let lower = base.to_lowercase();
    // Hotaru packages: .hmod/.hkernel install and .hbk restore go
    // through the loader Hotaru compat (Capability Consent etc.),
    // never through a HotaruMCUB user module.
    if lower.ends_with(".hmod") || lower.ends_with(".hkernel")
        || lower.ends_with(".hbk")
        || loader::is_archive_url(&base)
    {
        if let Some(py) = &st.py {
            let cmd = if lower.ends_with(".hbk") { "hbackup" } else { "ld" };
            let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
            if let Some(outputs) = py.hotaru_compat(
                cmd, "", &format!("{prefix}im"), chat_id,
                st.owner_id(), msg.id() as i64, message_json(msg)).await {
                render_py_outputs(client, msg, st, outputs).await;
                py.refresh_meta().await;
                sync_man_meta(st);
                return;
            }
        }
        edit(msg, &format!("{} <b>Hotaru compat is not loaded</b>",
            tg("5370843963559254781", "😖"))).await;
        return;
    }
    if !lower.ends_with(".py") {
        edit(msg, &reply_to_py).await;
        return;
    }
    let stem = base[..base.len() - 3].to_string();
    if !loader::valid_stem(&stem) {
        edit(msg, &reply_to_py).await;
        return;
    }
    if system::SYSTEM_MODULES.iter().any(|m| m.eq_ignore_ascii_case(&stem))
        && loader_cfg_bool("loader_protect_system")
    {
        edit(msg, &loader::loader_str(
            lang, "system_module_update_attempt",
            &[("module_name", &stem)])).await;
        return;
    }
    if file_size > loader::MAX_MODULE_BYTES {
        let mut log = loader::InstallLog::new(lang);
        log.add_key("log_critical",
                    &[("error", "module file too large")]);
        edit(msg, &log.failed_text()).await;
        return;
    }
    let _guard = st.install_lock.lock().await;
    let dir = ensure_modules_dir();
    let dest = dir.join(format!("{stem}.py"));
    let is_update = dest.exists();
    let mut log = loader::InstallLog::new(lang);
    log.add_key("log_downloading",
                &[("file_path", &dest.to_string_lossy())]);
    // Download to a temp file in modules_loaded, never over the
    // working module; a failed download leaves dest untouched.
    let temp = dir.join(format!("_{stem}.py.tmp.{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos()).unwrap_or(0)));
    match download_message_media_resilient(client, &reply, &temp).await {
        Ok(true) => {}
        other => {
            let err = match other {
                Err(e) => e,
                _ => "no media".into(),
            };
            let _ = std::fs::remove_file(&temp);
            log.add_key("log_critical", &[("error", &err)]);
            log.add_key("log_traceback", &[("traceback", &err)]);
            edit(msg, &log.failed_text()).await;
            return;
        }
    }
    log.add_key("log_downloaded", &[]);
    let bytes = match std::fs::read(&temp) {
        Ok(b) if b.len() <= loader::MAX_MODULE_BYTES => b,
        Ok(_) => {
            let _ = std::fs::remove_file(&temp);
            log.add_key("log_critical",
                        &[("error", "module file too large")]);
            edit(msg, &log.failed_text()).await;
            return;
        }
        Err(e) => {
            let _ = std::fs::remove_file(&temp);
            log.add_key("log_critical", &[("error", &e.to_string())]);
            edit(msg, &log.failed_text()).await;
            return;
        }
    };
    let _ = std::fs::remove_file(&temp);
    log.add_key("log_file_read", &[]);
    log.add_key("log_start", &[
        ("action", if is_update { "oбнoвлeниe" } else { "ycтaнoвкy" }),
        ("module_name", &stem),
    ]);
    log.add_key("log_filename", &[("filename", &base)]);
    log.add_key("log_checking_compatibility", &[]);
    let source = String::from_utf8_lossy(&bytes).to_string();
    // Classic Hotaru module sent as .py: HOTARU = {...} first
    // statement -> loader compat, not modules_loaded.
    let head: String = source.lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .take(3).collect::<Vec<_>>().join("\n");
    let head_trim = head.trim_start();
    let hotaru_classic = head_trim.strip_prefix("HOTARU")
        .map(|rest| {
            let rest = rest.trim_start();
            rest.strip_prefix('=')
                .map(|rest| rest.trim_start().starts_with('{'))
                .unwrap_or(false)
        })
        .unwrap_or(false);
    if hotaru_classic {
        if let Some(py) = &st.py {
            let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
            if let Some(outputs) = py.hotaru_compat(
                "ld", "", &format!("{prefix}im"), chat_id,
                st.owner_id(), msg.id() as i64, message_json(msg)).await {
                render_py_outputs(client, msg, st, outputs).await;
                py.refresh_meta().await;
                sync_man_meta(st);
                return;
            }
        }
        edit(msg, &format!("{} <b>Hotaru compat is not loaded</b>",
            tg("5370843963559254781", "😖"))).await;
        return;
    }
    match install_module_source(
        st, &stem, &bytes, prefix, lang, &mut log, None, Some(msg),
        false).await
    {
        Ok(outcome) => {
            edit_install_outcome(client, msg, st, &outcome).await;
        }
        Err(text) => {
            edit(msg, &loader::truncate_html(&text, 4000)).await;
        }
    }
}

/// Final install edit: banner webpage-media (invert) when the
/// module declares one and loader_show_banners is on, else text.
async fn edit_install_outcome(
    client: &Client, msg: &Message, st: &Arc<State>,
    outcome: &InstallOutcome,
) {
    if let Some(banner) = &outcome.banner {
        if edit_webpage(client, msg, st, &outcome.text, banner, true).await {
            return;
        }
    }
    edit(msg, &outcome.text).await;
}

/// settings clear* with the original confirm texts. The inline danger
/// form is the primary path (clear_form_cmd); this is the plain
/// fallback: a second `<prefix>clear… confirm` within 120 s, so a
/// single accidental command never deletes anything.
async fn clear_cmd(msg: &Message, st: &Arc<State>, kind: &str, args: &str, prefix: &str, lang: &str) {
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let confirmed = args.trim().eq_ignore_ascii_case("confirm") && {
        let mut pending = st.clear_pending.lock().await;
        match pending.remove(kind) {
            Some((chat, at)) => chat == chat_id && at.elapsed() < Duration::from_secs(120),
            None => false,
        }
    };
    if !confirmed {
        st.clear_pending.lock().await
            .insert(kind.to_string(), (chat_id, Instant::now()));
        let (text, _) = system::clear_confirm_form(kind, lang);
        let name = match kind {
            "db" => "cleardb",
            "modules" => "clearmodules",
            _ => "clearcache",
        };
        edit(msg, &format!("{text}\n\n<code>{prefix}{name} confirm</code>")).await;
        return;
    }
    if kind == "cache" {
        // Original clears the in-memory kernel cache only.
        st.seen.lock().await.clear();
    }
    let _guard = st.install_lock.lock().await;
    let text = system::clear_callback(kind, lang).unwrap_or_default();
    if kind == "modules" {
        // Files are gone: unload them from the sidecar now, not at
        // the next restart, and refresh man meta.
        if let Some(py) = &st.py {
            let _ = py.reload().await;
        }
        sync_man_meta(st);
    }
    edit(msg, &text).await;
}


/// Reply target for the security commands whose original form is
/// "reply, @username or ID": with empty args the replied-to
/// message's author id becomes the argument (system.rs alone
/// cannot see the reply). Explicit args always win; a channel /
/// anonymous-admin sender is not a user target.
async fn reply_sender_id(msg: &Message) -> Option<i64> {
    if msg.reply_to_message_id().is_none() {
        return None;
    }
    match msg.get_reply().await {
        Ok(Some(reply)) => reply.sender_id().and_then(|peer| {
            (peer.kind() == grammers_session::types::PeerKind::User)
                .then(|| peer.bare_id())
                .flatten()
        }),
        _ => None,
    }
}

async fn reply_target_args(msg: &Message, args: &str) -> String {
    if !args.trim().is_empty() {
        return args.to_string();
    }
    match reply_sender_id(msg).await {
        Some(id) => id.to_string(),
        None => args.to_string(),
    }
}

/// Commands that take their user target from the reply when bare.
fn reply_target_command(name: &str) -> bool {
    matches!(name, "addsudo" | "unsudo" | "addadmin" | "unadmin"
        | "sec" | "id" | "rules")
}

/// Owner command path. `edited` = MessageEdited delivery (commands run,
/// watchers do not); `dedup_exempt` = admin/sudo copy already marked.
async fn handle(client: Client, msg: Message, st: Arc<State>, edited: bool, dedup_exempt: bool) {
    let text = msg.text().to_string();
    let (prefix, aliases, lang, piped) = {
        let c = st.cfg.lock().await;
        let piped = c.extra.get("piped").and_then(|v| v.as_bool()).unwrap_or(true);
        (c.command_prefix.clone(), c.aliases.clone(), c.language.clone(), piped)
    };
    // Long cfg value pending capture: the owner's next own
    // message is the value, not a command/watcher event. A
    // prefix command cancels the pending and falls through.
    if !edited && cfg_pending_capture(&msg, &st, &prefix, &lang).await {
        return;
    }
    if !edited {
        spawn_watcher(client.clone(), msg.clone(), Arc::clone(&st), true);
    }
    // via_bot messages reach watchers but never the command dispatcher.
    if !text.starts_with(&prefix) || msg.via_bot_id().is_some() {
        return;
    }
    st.freeze_gate().await;
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    if !dedup_exempt && !st.dedup_mark(chat_id, msg.id(), &text).await {
        return;
    }
    sync_man_meta(&st);
    let body = &text[prefix.len()..];
    let mut parts = body.splitn(2, char::is_whitespace);
    let raw_name = parts.next().unwrap_or("").to_lowercase();
    let raw_args = parts.next().unwrap_or("").trim().to_string();
    let (name, args) = resolve_alias(&raw_name, &raw_args, &aliases);
    // pipeline: cmd | cmd (system::parse_pipeline), only when piped is on
    if piped && system::is_pipeline(&text, &prefix) {
        let sender_id = msg.sender_id().and_then(|p| p.bare_id()).unwrap_or(0);
        // Bare security segment (.ping | .addsudo) by reply too;
        // fetch the reply author only when such a segment exists.
        let reply_target = if system::parse_pipeline(&text).iter().any(|(_, seg)| {
            let seg = seg.trim().trim_start_matches(&prefix);
            let raw = seg.split_whitespace().next().unwrap_or("").to_lowercase();
            reply_target_command(&resolve_alias(&raw, "", &aliases).0)
        }) {
            reply_sender_id(&msg).await
        } else {
            None
        };
        let mut last = String::new();
        let mut last_is_man_rich = false;
        let mut handled_any = false;
        for (op, seg) in system::parse_pipeline(&text) {
            // && runs only after output, || only after no output.
            if (op == "&&" && last.trim().is_empty() && handled_any)
                || (op == "||" && !last.trim().is_empty())
            {
                continue;
            }
            let seg = seg.trim().trim_start_matches(&prefix).to_string();
            let mut sp = seg.splitn(2, char::is_whitespace);
            let sn_raw = sp.next().unwrap_or("").to_lowercase();
            let sa_raw = sp.next().unwrap_or("").trim().to_string();
            let (sn, sa) = resolve_alias(&sn_raw, &sa_raw, &aliases);
            let sa = if sa.trim().is_empty() && reply_target_command(&sn) {
                reply_target.map(|id| id.to_string()).unwrap_or(sa)
            } else {
                sa
            };
            // Original piped semantics: .piped/.aliases/.setprefix in a
            // pipeline return data instead of toggling/listing; the
            // evaluator takes pipe_input when no code is given.
            let special = match sn.as_str() {
                "piped" => Some(
                    if piped { "true" } else { "false" }.to_string()),
                "aliases" => {
                    let c = st.cfg.lock().await;
                    if c.aliases.is_empty() {
                        Some("no aliases".to_string())
                    } else {
                        let mut pairs: Vec<_> = c.aliases.iter().collect();
                        pairs.sort_by(|a, b| a.0.cmp(b.0));
                        Some(pairs.iter()
                            .map(|(a, b)| format!("{a} -> {b}"))
                            .collect::<Vec<_>>().join("\n"))
                    }
                }
                "setprefix" if sa.trim().is_empty() => Some(prefix.clone()),
                _ => None,
            };
            if let Some(out) = special {
                last = out;
                last_is_man_rich = false;
                handled_any = true;
                continue;
            }
            let sa = if matches!(sn.as_str(), "py" | "js" | "rb" | "go" | "rs")
                && sa.trim().is_empty() && !last.trim().is_empty()
            {
                last.clone()
            } else {
                sa
            };
            if sn == "py" {
                if let Some(py) = &st.py {
                    let outputs = py.eval_py(&sa, message_json(&msg)).await;
                    handled_any = true;
                    for output in outputs {
                        if output.kind == "eval" {
                            let ex = &output.extra;
                            let stdout = ex.get("stdout")
                                .and_then(Json::as_str).unwrap_or("");
                            let result = ex.get("result")
                                .and_then(Json::as_str).unwrap_or("");
                            let error = ex.get("error")
                                .and_then(Json::as_str).unwrap_or("");
                            last = if !error.is_empty() {
                                error.to_string()
                            } else if !result.is_empty() {
                                result.to_string()
                            } else {
                                stdout.trim_end_matches('\n').to_string()
                            };
                        }
                    }
                }
                continue;
            }
            // Same py-first rule as the plain path: an installed
            // module command beats the system namesake in a pipeline
            // too; found=false falls through to system.
            let mut py_handled = false;
            if !PY_FIRST_RESERVED.contains(&sn.as_str()) {
                if let Some(py) = &st.py {
                    let status = py
                        .dispatch_status_extra(&sn, &sa, &seg, chat_id,
                                               sender_id, msg.id() as i64,
                                               message_json(&msg))
                        .await;
                    if status.found {
                        py_handled = true;
                        handled_any = true;
                        let joined: Vec<String> = status.outputs.iter()
                            .map(|o| o.html.clone()).collect();
                        if !joined.join("").trim().is_empty() {
                            last = joined.join("\n\n");
                        }
                    }
                }
            }
            if py_handled {
                last_is_man_rich = false;
            }
            if !py_handled {
                if let Some(out) = system::handle_system(
                    &sn, &sa, &prefix, &lang)
                {
                    // man/help system output is rich HTML now;
                    // remember it so the final render is a rich
                    // edit, not a plain blockquote conversion.
                    last_is_man_rich = matches!(sn.as_str(), "man" | "help");
                    last = out;
                    handled_any = true;
                }
            }
        }
        if last_is_man_rich && !last.is_empty() {
            if !rich_edit_msg(&st, &msg, &last).await {
                edit(&msg, man_no_inline_text(&lang)).await;
            }
        } else if !last.is_empty() {
            edit(&msg, &last).await;
        }
        if !handled_any { st.dedup_unmark(chat_id, msg.id()).await; }
        if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
        if system::parse_pipeline(&text).iter().any(|(_, seg)| {
            let seg = seg.trim().trim_start_matches(&prefix);
            let n = seg.split_whitespace().next().unwrap_or("").to_lowercase();
            let (n, _) = resolve_alias(&n, "", &aliases);
            n == "setlang" || n == "reloadlang"
        }) {
            sync_py_language(&client, Some(&msg), &st, chat_id).await;
        }
        return;
    }
    // Installed Python module commands first (except core loader/
    // config/man/restart names): system/builtin handlers used to
    // shadow them, so a module installed via .im looked dead when
    // its command name collided with a system command.
    if !PY_FIRST_RESERVED.contains(&name.as_str()) {
        if let Some(py) = &st.py {
            // No command-name cache gate: regex commands, guest/bot
            // names and runtime-registered commands are not in the
            // cache and used to fall into system shadowing. The
            // sidecar answers found/denied; denied must not fall
            // through to the system namesake either.
            let sender_id = msg.sender_id()
                .and_then(|p| p.bare_id()).unwrap_or(0);
            let status = py
                .dispatch_status_extra(&name, &args, &text, chat_id,
                                       sender_id, msg.id() as i64,
                                       message_json(&msg))
                .await;
            if status.found {
                render_py_outputs(&client, &msg, &st, status.outputs).await;
                if let Ok(c) = load_config() {
                    *st.cfg.lock().await = c;
                }
                return;
            }
        }
    }
    // Form/loading commands first: handle_system returns plain text
    // only, so man/api_protection/clear confirm/tr reply+quote are
    // rendered here through InlineShared (system.rs builders).
    match name.as_str() {
        "man" | "help" => {
            man_form_cmd(&client, &msg, &st, &args, &prefix, &lang).await;
            if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
            return;
        }
        "iman" => {
            // Original: send "@bot man [args]" (guest mode), delete command.
            match bot_username(&st).await {
                Some(bot) => {
                    let text = format!("@{} man {}", bot.trim_start_matches('@'), args.trim())
                        .trim().to_string();
                    let _ = client.send_message(
                        cached_message_peer_ref(&msg).await,
                        InputMessage::new().text(text),
                    ).await;
                    if api_gate("DeleteMessages").is_ok() {
                        let _ = msg.delete().await;
                    }
                }
                None => {
                    edit(&msg, if lang == "ru" {
                        "Inline бот не настроен\n\nУстановите inline_bot_token в config"
                    } else {
                        "Inline bot not configured\n\nSet inline_bot_token in config"
                    }).await;
                }
            }
            return;
        }
        "api_protection" if args.trim().is_empty() => {
            if api_protection_form_cmd(&client, &msg, &st, &lang).await {
                if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
                return;
            }
        }
        "clearcache" | "clearmodules" | "cleardb" if args.trim() != "confirm" => {
            let kind = match name.as_str() {
                "clearmodules" => "modules",
                "cleardb" => "db",
                _ => "cache",
            };
            if clear_form_cmd(&client, &msg, &st, kind, &prefix, &lang).await {
                if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
                return;
            }
        }
        "tr" => {
            tr_cmd_main(&msg, &args, &lang).await;
            if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
            return;
        }
        // Terminal: per-(chat,slot) streaming edits + buttons; the
        // synchronous system.rs slots stay for guest/pipeline paths.
        "t" | "terminal" => {
            terminal_cmd_main(&client, &msg, &st, &args, &prefix, &lang).await;
            return;
        }
        "tkill" => {
            tkill_cmd_main(&msg, &st, &args, &lang).await;
            return;
        }
        "ti" => {
            ti_cmd_main(&msg, &st, &args, &lang).await;
            return;
        }
        "iterm" | "it" => {
            iterm_cmd_main(&client, &msg, &st, &args, &lang).await;
            return;
        }
        // evaluator.py: py in the sidecar, js/rb/go/rs subprocess;
        // rich card / file rendering here, design in system.rs.
        "py" => {
            py_cmd_main(&client, &msg, &st, &args, &prefix, &lang).await;
            return;
        }
        "js" | "rb" | "go" | "rs" => {
            evaluator_cmd_main(&client, &msg, &st, &name, &args, &lang).await;
            return;
        }
        // tester.py logs/teaser: form + file paths here.
        "logs" => {
            logs_cmd_main(&client, &msg, &st, &args, &lang).await;
            return;
        }
        "teaser" => {
            teaser_cmd_main(&client, &msg, &st, &args, &prefix, &lang).await;
            return;
        }
        // settings.py paths needing the message/reply/file.
        "setprefix" => {
            setprefix_cmd_main(&client, &msg, &st, &args, &prefix, &lang).await;
            if let Ok(c) = load_config() {
                let new_prefix = c.command_prefix.clone();
                *st.cfg.lock().await = c;
                if new_prefix != prefix {
                    sync_prefix(&st, &new_prefix).await;
                }
            }
            return;
        }
        "addalias" => {
            addalias_cmd_main(&msg, &st, &args, &prefix, &lang).await;
            if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
            return;
        }
        "iloadalias" | "ila" | "loadaliases" | "la" => {
            iloadalias_cmd_main(&client, &msg, &st, &args, &lang).await;
            if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
            return;
        }
        "unla" | "aliasload" | "al" => {
            unla_cmd_main(&client, &msg, &st, &prefix, &lang).await;
            return;
        }
        "installation" => {
            installation_form_cmd(&client, &msg, &st, &lang).await;
            return;
        }
        "setlang" if args.trim().is_empty() => {
            if setlang_form_cmd(&client, &msg, &st, &lang).await {
                if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
                return;
            }
        }
        // Bare .sec works by reply too; without a target (or
        // without an inline bot for the form) the system text
        // screen answers with the same reply-resolved target.
        "sec" => {
            let args = reply_target_args(&msg, &args).await;
            if sec_form_cmd(&client, &msg, &st, &args, &prefix, &lang).await {
                if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
                return;
            }
            if let Some(out) = system::handle_system("sec", &args, &prefix, &lang) {
                edit(&msg, &out).await;
                if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
                return;
            }
        }
        // addsudo/unsudo/addadmin/unadmin/id/rules by reply: bare
        // command on someone's message targets its author.
        "addsudo" | "unsudo" | "addadmin" | "unadmin" | "id" | "rules" => {
            let args = reply_target_args(&msg, &args).await;
            if let Some(out) = system::handle_system(&name, &args, &prefix, &lang) {
                edit(&msg, &out).await;
                if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
                return;
            }
        }
        "cfg" | "config" => {
            if cfg_form_cmd(&client, &msg, &st, &args, &lang).await {
                if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
                return;
            }
        }
        "set_inline_bot" => {
            set_inline_bot_cmd(&client, &msg, &st, &args, &prefix, &lang).await;
            if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
            return;
        }
        "log_setup" | "log_bot" => {
            log_setup_cmd(&client, &msg, &st, &args, &prefix, &lang).await;
            if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
            return;
        }
        // dlm: bare -> catalog form; URL/name/-send/-list in
        // dlm_cmd_main (original cmd_dlm + _run_dlm_install).
        "dlm" | "dlmod" => {
            dlm_cmd_main(&client, &msg, &st, &args, &prefix, &lang).await;
            if let Ok(c) = load_config() { *st.cfg.lock().await = c; }
            return;
        }
        _ => {}
    }
    if matches!(name.as_str(), "update" | "updates" | "checkupdate") {
        update_cmd_main(&msg, &name, &args, &prefix, &lang).await;
        if let Ok(c) = load_config() {
            *st.cfg.lock().await = c;
        }
        return;
    }
    if system::SYSTEM_COMMANDS.contains(&name.as_str()) {
        if let Some(out) = system::handle_system(&name, &args, &prefix, &lang) {
            edit(&msg, &out).await;
            if let Ok(c) = load_config() {
                let new_prefix = c.command_prefix.clone();
                *st.cfg.lock().await = c;
                if new_prefix != prefix {
                    sync_prefix(&st, &new_prefix).await;
                }
            }
            if name == "setlang" || name == "reloadlang" {
                sync_py_language(&client, Some(&msg), &st, chat_id).await;
            }
            return;
        }
    }
    match name.as_str() {
        "ping" => ping_cmd(&client, &msg, &st, &lang).await,
        "man" | "help" | "iman" => {
            edit(&msg, man_no_inline_text(&lang)).await;
        }
        "manhide" | "manunhide" => {
            let mut c = st.cfg.lock().await;
            if name == "manhide" { if !c.hidden_modules.contains(&args) { c.hidden_modules.push(args.clone()); } }
            else { c.hidden_modules.retain(|h| h != &args); }
            save_config(&c);
            edit(&msg, &format!("✅ <code>{}</code>", esc(&args))).await;
        }
        "info" => info_cmd(&client, &msg, &st, &lang).await,
        "mcub" => mcub_cmd(&client, &msg, &st).await,
        "mcubinfo" => mcubinfo_cmd(&msg, &lang).await,
        "sh" => {
            if args.is_empty() { edit(&msg, "❌ <code>sh &lt;command&gt;</code>").await; return; }
            edit(&msg, &format!("🎛 <code>{}</code>\n⏳", esc(&args))).await;
            let out = run_shell(&args).await;
            edit(&msg, &format!("🎛 <code>{}</code>\n<blockquote expandable><code>{}</code></blockquote>", esc(&args), esc(&out))).await;
        }
        "py" => {
            let out = run_shell(&format!("python3 -c {}", shell_quote(&args))).await;
            edit(&msg, &format!("🐍 <code>{}</code>\n<blockquote expandable><code>{}</code></blockquote>", esc(&args), esc(&out))).await;
        }
        "js" => { let o = run_shell(&format!("node -e {}", shell_quote(&args))).await; edit(&msg, &format!("<code>{}</code>", esc(&o))).await; }
        "rb" => { let o = run_shell(&format!("ruby -e {}", shell_quote(&args))).await; edit(&msg, &format!("<code>{}</code>", esc(&o))).await; }
        "id" => {
            let sender = msg.sender_id().map(|p| format!("{p:?}")).unwrap_or_default();
            let reply = msg.reply_to_message_id().map(|i| i.to_string()).unwrap_or_default();
            edit(&msg, &format!("🆔 chat: <code>{:?}</code>\n👤 sender: <code>{}</code>\n💬 message: <code>{}</code>\n↩️ reply: <code>{}</code>", msg.peer_id(), esc(&sender), msg.id(), reply)).await;
        }
        "setprefix" => {
            let new_prefix = args.split_whitespace().next().unwrap_or("").to_string();
            if new_prefix.is_empty() {
                edit(&msg, &format!("prefix: <code>{}</code>", esc(&prefix))).await;
                return;
            }
            let any_prefix = st.cfg.lock().await.extra
                .get("settings_any_prefix").and_then(|v| v.as_bool()).unwrap_or(false);
            if new_prefix.chars().count() > 1 && !any_prefix {
                edit(&msg, &format!("{} <b>{}</b>", tg("5767151002666929821", "🚫"),
                    if lang == "ru" { "Префикс должен быть одним символом" }
                    else { "Prefix must be one character" })).await;
                return;
            }
            let old = prefix.clone();
            {
                let mut c = st.cfg.lock().await;
                c.command_prefix = new_prefix.clone();
                c.extra.insert("prefix_base_v2".into(),
                    serde_json::Value::Bool(true));
                c.extra.insert("prefix_base_v3".into(),
                    serde_json::Value::Bool(true));
                c.extra.insert("prefix_base_v4".into(),
                    serde_json::Value::Bool(true));
                c.extra.insert("prefix_base_v5".into(),
                    serde_json::Value::Bool(true));
                c.extra.insert("prefix_base_v6".into(),
                    serde_json::Value::Bool(true));
                c.extra.insert("prefix_base_v7".into(),
                    serde_json::Value::Bool(true));
                save_config(&c);
            }
            sync_prefix(&st, &new_prefix).await;
            edit(&msg, &format!("✅ prefix: <code>{}</code> → <code>{}</code>",
                esc(&old), esc(&new_prefix))).await;
        }
        "addalias" => {
            match args.split_once('=') {
                Some((a, cmd)) if !a.trim().is_empty() && !cmd.trim().is_empty() => {
                    let alias = a.trim().trim_start_matches(['.', '?', '!', '/']).to_lowercase();
                    let target = cmd.trim().trim_start_matches(['.', '?', '!', '/']).to_string();
                    let target_name = target.split_whitespace().next().unwrap_or("").to_lowercase();
                    let known = BUILTIN_COMMANDS.contains(&target_name.as_str())
                        || system::SYSTEM_COMMANDS.contains(&target_name.as_str())
                        || COMMANDS.iter().any(|c| c.name == target_name)
                        || aliases.contains_key(&target_name)
                        || st.py.as_ref().map(|py| py.commands().iter().any(|c| c == &target_name)).unwrap_or(false);
                    if !known {
                        edit(&msg, &format!("{} <b>{}</b> <code>{}</code>",
                            tg("5767151002666929821", "🚫"),
                            if lang == "ru" { "Команда не найдена:" } else { "Command not found:" },
                            esc(&target_name))).await;
                        return;
                    }
                    {
                        let mut c = st.cfg.lock().await;
                        c.aliases.insert(alias.clone(), target.clone());
                        save_config(&c);
                    }
                    edit(&msg, &format!("{} <code>{}{}</code> → <code>{}{}</code>",
                        tg("5902002809573740949", "✅"), prefix, esc(&alias),
                        prefix, esc(&target))).await;
                }
                _ => { edit(&msg, &format!("❌ <code>{prefix}addalias alias=command</code>")).await; }
            }
        }
        "delalias" => {
            let alias = args.trim().to_lowercase();
            let removed = {
                let mut c = st.cfg.lock().await;
                let removed = c.aliases.remove(&alias).is_some();
                if removed { save_config(&c); }
                removed
            };
            if removed {
                edit(&msg, &format!("{} <code>{}{}</code>",
                    tg("5902002809573740949", "✅"), prefix, esc(&alias))).await;
            } else {
                edit(&msg, &format!("{} <b>{}</b> <code>{}</code>",
                    tg("5767151002666929821", "🚫"),
                    if lang == "ru" { "Алиас не найден:" } else { "Alias not found:" },
                    esc(&alias))).await;
            }
        }
        "aliases" => {
            let c = st.cfg.lock().await;
            if c.aliases.is_empty() {
                edit(&msg, if lang == "ru" { "📋 Алиасы отсутствуют." } else { "📋 No aliases." }).await;
            } else {
                let mut pairs: Vec<_> = c.aliases.iter().collect();
                pairs.sort_by(|a, b| a.0.cmp(b.0));
                let list: Vec<String> = pairs.iter()
                    .map(|(a, b)| format!("<code>{}{} </code>-><code> {}{}</code>",
                        prefix, esc(a), prefix, esc(b)))
                    .collect();
                edit(&msg, &format!("<blockquote expandable>{}</blockquote>", list.join("\n"))).await;
            }
        }
        "installation" => { installation_form_cmd(&client, &msg, &st, &lang).await; }
        "support" => { edit(&msg, &support_text(&lang)).await; }
        "source" => { edit(&msg, &source_text(&lang)).await; }
        "addrepo" => {
            let raw_url = args.split_whitespace().next().unwrap_or("");
            if raw_url.is_empty() {
                edit(&msg, &loader::loader_str(&lang, "addrepo_usage",
                                                &[("prefix", &prefix)])).await;
                return;
            }
            let _guard = st.install_lock.lock().await;
            let url = match loader::normalize_repo_url(raw_url) {
                Ok(url) => url,
                Err(e) => {
                    edit(&msg, &format!("{} <b>URL blocked: {}</b>",
                        loader::emoji("warning"), esc(&e))).await;
                    return;
                }
            };
            if let Err(e) = loader::validate_remote_url(&url).await {
                edit(&msg, &format!("{} <b>URL blocked: {}</b>",
                    loader::emoji("warning"), esc(&e))).await;
                return;
            }
            {
                let c = st.cfg.lock().await;
                let dup = url == DLM_DEFAULT_REPO
                    || c.repositories.iter().any(|r| {
                        loader::normalize_repo_url(r)
                            .map(|n| n == url).unwrap_or(false)
                    });
                if dup {
                    edit(&msg, &format!("{} <b>Repository already exists</b>",
                        loader::emoji("warning"))).await;
                    return;
                }
            }
            // get_modules_list: modules.ini + full.txt merged, parsed
            // names only; empty result does not add the repo.
            let mut modules: Vec<String> = Vec::new();
            for index in ["modules.ini", "full.txt"] {
                if let Ok(text) = loader::fetch_text(
                    &format!("{url}/{index}"),
                    loader::MAX_REPO_BYTES, 15).await
                {
                    for name in loader::parse_repo_list(&text) {
                        if !modules.iter()
                            .any(|m| m.eq_ignore_ascii_case(&name))
                        {
                            modules.push(name);
                        }
                    }
                }
            }
            if modules.is_empty() {
                edit(&msg, &format!(
                    "{} <b>Could not retrieve module list</b>",
                    loader::emoji("warning"))).await;
                return;
            }
            {
                let mut c = st.cfg.lock().await;
                c.repositories.push(url.clone());
                save_config(&c);
            }
            st.dlm_cache.lock().await.remove(&url);
            edit(&msg, &format!(
                "{} <b>Repository added ({} modules)</b>",
                loader::emoji("success"), modules.len())).await;
        }
        "delrepo" => {
            let raw = args.split_whitespace().next().unwrap_or("");
            if raw.is_empty() {
                edit(&msg, &loader::loader_str(&lang, "delrepo_usage",
                                                &[("prefix", &prefix)])).await;
                return;
            }
            let _guard = st.install_lock.lock().await;
            // 1-based index over user repositories only, like the
            // original (catalog numbering includes the default repo
            // as #1, so delrepo N is catalog #(N+1)).
            let parsed = raw.parse::<usize>().ok().filter(|i| *i >= 1);
            let removed = match parsed {
                Some(i) => {
                    let mut c = st.cfg.lock().await;
                    if i <= c.repositories.len() {
                        let repo = c.repositories.remove(i - 1);
                        save_config(&c);
                        st.dlm_cache.lock().await.remove(
                            repo.trim_end_matches('/'));
                        true
                    } else { false }
                }
                None => false,
            };
            if removed {
                edit(&msg, &format!("{} <b>Repository removed</b>",
                    loader::emoji("success"))).await;
            } else {
                edit(&msg, &format!("{} <b>Invalid index</b>",
                    loader::emoji("warning"))).await;
            }
        }
        "iload" | "im" | "loadmod" | "lm" => iload_cmd(&client, &msg, &st, &args, &prefix, &lang).await,
        // dlm URL/name/-send/-list/catalog all go through dlm_cmd_main
        // (early dispatch above); this branch is unreachable fallback.
        "dlm" | "dlmod" => {
            dlm_cmd_main(&client, &msg, &st, &args, &prefix, &lang).await;
        }
        "um" | "unloadmod" | "ulm" => {
            // Token parse (original): -f/--force anywhere, names are
            // comma-separated; a name containing "-f" survives.
            let mut force = false;
            let mut name_parts: Vec<String> = Vec::new();
            for part in args.split_whitespace() {
                if part == "-f" || part == "--force" {
                    force = true;
                } else {
                    name_parts.push(part.to_string());
                }
            }
            let names: Vec<String> = name_parts.join(" ")
                .split(',').map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty()).collect();
            if names.is_empty() {
                edit(&msg, &loader::loader_str(&lang, "um_usage",
                                                &[("prefix", &prefix)])).await;
                return;
            }
            let _guard = st.install_lock.lock().await;
            let mut removed: Vec<String> = Vec::new();
            let mut wiped: Vec<String> = Vec::new();
            let mut failed: Vec<String> = Vec::new();
            let mut wipe_names: Vec<String> = Vec::new();
            for name in &names {
                if system::SYSTEM_MODULES.iter()
                    .any(|m| m.eq_ignore_ascii_case(name))
                    && loader_cfg_bool("loader_protect_system")
                {
                    failed.push(loader::loader_str(&lang, "um_system_module",
                        &[("module_name", name.as_str())]));
                    continue;
                }
                match resolve_module_entry(&st, name) {
                    ResolveModule::NotFound => {
                        failed.push(loader::loader_str(&lang, "um_not_found",
                            &[("module_name", name.as_str())]));
                    }
                    ResolveModule::Ambiguous(stems) => {
                        failed.push(format!(
                            "<code>{}</code> - ambiguous: {}",
                            esc(name), esc(&stems.join(", "))));
                    }
                    ResolveModule::Found(entry) => {
                        let Some(file) = &entry.file else {
                            // Hotaru module: no .py file, unload is
                            // still .um — internal compat removes it
                            // from the registry (no .hmods command).
                            let display = entry.names.last()
                                .cloned().unwrap_or_else(|| entry.stem.clone());
                            let mut done = false;
                            if let Some(py) = &st.py {
                                if let Some(outputs) = py.hotaru_compat(
                                    "hmods",
                                    &format!("remove {}", entry.stem),
                                    &format!("{prefix}um {}", entry.stem),
                                    msg.peer_id().bot_api_dialog_id().unwrap_or(0),
                                    st.owner_id(), msg.id() as i64,
                                    message_json(&msg)).await {
                                    done = outputs.iter().any(|o| {
                                        o.html.contains("✅ remove")
                                            || o.text.contains("✅ remove")
                                    });
                                }
                            }
                            if done {
                                store_module_source(&entry.stem, None);
                                store_module_source(&display, None);
                                wipe_names.extend(entry.names.clone());
                                removed.push(display);
                            } else {
                                failed.push(loader::loader_str(&lang, "um_not_found",
                                    &[("module_name", name.as_str())]));
                            }
                            continue;
                        };
                        let display = entry.names.last()
                            .cloned().unwrap_or_else(|| entry.stem.clone());
                        let mut ok = std::fs::remove_file(file).is_ok()
                            || !file.exists();
                        if let Some(package) = loader::module_package_dir(
                            &modules_dir(), &entry.stem)
                        {
                            ok = std::fs::remove_dir_all(&package).is_ok()
                                && ok;
                        }
                        if ok {
                            store_module_source(&entry.stem, None);
                            store_module_source(&display, None);
                            wipe_names.extend(entry.names.clone());
                            removed.push(display);
                        } else {
                            failed.push(loader::loader_str(&lang, "um_not_found",
                                &[("module_name", name.as_str())]));
                        }
                    }
                }
            }
            let mut reload_error: Option<String> = None;
            if !removed.is_empty() {
                match &st.py {
                    Some(py) => {
                        if let Err(e) = py.reload().await {
                            reload_error = Some(e);
                        }
                    }
                    None => {
                        reload_error = Some(
                            "Python sidecar is not running".into());
                    }
                }
                sync_man_meta(&st);
                if force && reload_error.is_none() {
                    // delete_module_config + sidecar db/config wipe,
                    // after reload so the sidecar cannot rewrite it.
                    wipe_module_data(&wipe_names);
                    wiped = removed.clone();
                }
            }
            let mut parts: Vec<String> = Vec::new();
            if !removed.is_empty() {
                parts.push(format!("{}\n<blockquote>{}</blockquote>",
                    loader::loader_str(&lang, "um_success_header",
                        &[("count", &removed.len().to_string())]),
                    removed.iter()
                        .map(|m| format!("<code>{}</code>", esc(m)))
                        .collect::<Vec<_>>().join(", ")));
                if force && !wiped.is_empty() {
                    parts.push(format!("\n{} <b>{}</b>",
                        loader::emoji("process"),
                        loader::loader_str(&lang, "um_data_wiped", &[])));
                }
            }
            if let Some(e) = reload_error {
                failed.push(format!("<code>{}</code>", esc(&e)));
            }
            if !failed.is_empty() {
                parts.push(format!("{}\n<blockquote>{}</blockquote>",
                    loader::loader_str(&lang, "um_failed_header",
                        &[("count", &failed.len().to_string())]),
                    failed.join("\n")));
            }
            edit(&msg, &loader::truncate_html(&parts.join("\n"), 4000)).await;
        }
        "unlm" => {
            let name = args.split_whitespace().next().unwrap_or("")
                .to_string();
            if name.is_empty() {
                edit(&msg, &loader::loader_str(&lang, "unlm_usage",
                                                &[("prefix", &prefix)])).await;
                return;
            }
            let _guard = st.install_lock.lock().await;
            match resolve_module_entry(&st, &name) {
                ResolveModule::NotFound => {
                    edit(&msg, &loader::loader_str(&lang, "module_not_found_um",
                        &[("module_name", &name)])).await;
                }
                ResolveModule::Ambiguous(stems) => {
                    edit(&msg, &format!(
                        "{} <b>Module <code>{}</code> is ambiguous: {}</b>",
                        loader::emoji("warning"), esc(&name),
                        esc(&stems.join(", ")))).await;
                }
                ResolveModule::Found(entry) => {
                    let display = entry.names.last()
                        .cloned().unwrap_or_else(|| entry.stem.clone());
                    let Some(path) = &entry.file else {
                        edit(&msg, &loader::loader_str(&lang, "module_file_not_found", &[])).await;
                        return;
                    };
                    let source = std::fs::read_to_string(path)
                        .unwrap_or_default();
                    if loader::has_scop_flag(&source, "no_unlm")
                        || loader::has_scop_flag(&source, "no_ml")
                    {
                        edit(&msg, &loader::loader_str(&lang, "module_protection_unlm",
                            &[("module", &display)])).await;
                        return;
                    }
                    if !path.exists() {
                        edit(&msg, &loader::loader_str(&lang, "module_file_not_found", &[])).await;
                        return;
                    }
                    edit(&msg, &loader::loader_str(&lang, "uploading_module",
                        &[("module_name", &display)])).await;
                    match client.upload_file(path).await {
                        Ok(uploaded) => {
                            let source_link = module_source_url(&display)
                                .or_else(|| module_source_url(&entry.stem))
                                .map(|url| source_link_text(&url))
                                .unwrap_or_default();
                            let caption = loader::loader_str(&lang, "file_upload_caption", &[
                                    ("module_name", &display),
                                    ("prefix", &prefix),
                                    ("source_link", &source_link),
                                ]);
                            let input = InputMessage::new()
                                .html(caption).document(uploaded);
                            if msg.edit(input).await.is_err() {
                                edit(&msg, &loader::loader_str(&lang, "module_file_not_found",
                                    &[])).await;
                            }
                        }
                        Err(e) => {
                            edit(&msg, &format!("{} <code>{}</code>",
                                loader::emoji("error"),
                                esc(&e.to_string()))).await;
                        }
                    }
                }
            }
        }
        "reload" => {
            let name = args.split_whitespace().next().unwrap_or("")
                .to_string();
            let _guard = st.install_lock.lock().await;
            if name.is_empty() {
                let entries = module_entries(&st);
                if entries.is_empty() {
                    edit(&msg, &loader::loader_str(&lang, "no_modules",
                                                    &[])).await;
                    return;
                }
                edit(&msg, &loader::loader_str(&lang, "reload_all",
                                                &[])).await;
                match &st.py {
                    Some(py) => match py.reload().await {
                        Ok(_) => {
                            sync_man_meta(&st);
                            let errors = py.load_errors();
                            let total = entries.len();
                            let failed: Vec<String> = entries.iter()
                                .filter(|e| errors.iter().any(|err| {
                                    err.starts_with(
                                        &format!("{}.py", e.stem))
                                }))
                                .map(|e| e.stem.clone()).collect();
                            let success = total.saturating_sub(failed.len());
                            let text = if failed.is_empty() {
                                if total == 1 {
                                    loader::loader_str(&lang, "reload_all_success_one", &[
                                            ("count", "1"),
                                            ("name", &entries[0].stem),
                                        ])
                                } else {
                                    loader::loader_str(&lang, "reload_all_success",
                                        &[("count",
                                           &format!("✓ {success}"))])
                                }
                            } else {
                                let mut failed_list = String::new();
                                for failed_name in failed.iter().take(10) {
                                    failed_list += &loader::loader_str(&lang, "failed_module",
                                        &[("name", failed_name)]);
                                }
                                if failed.len() > 10 {
                                    failed_list += &loader::loader_str(&lang, "and_more",
                                        &[("count",
                                           &(failed.len() - 10)
                                               .to_string())]);
                                }
                                if success > 0 {
                                    loader::loader_str(&lang, "reload_all_partial", &[
                                            ("success_count",
                                             &format!("✓ {success}")),
                                            ("failed_count",
                                             &failed.len().to_string()),
                                            ("failed_list", &failed_list),
                                        ])
                                } else {
                                    loader::loader_str(&lang, "reload_all_failed", &[
                                            ("count",
                                             &failed.len().to_string()),
                                            ("failed_list", &failed_list),
                                        ])
                                }
                            };
                            edit(&msg, &loader::truncate_html(
                                &text, 4000)).await;
                        }
                        Err(_) => {
                            edit(&msg, &loader::loader_str(&lang, "reload_error", &[])).await;
                        }
                    },
                    None => {
                        edit(&msg, &loader::loader_str(&lang, "no_modules",
                                                        &[])).await;
                    }
                }
                return;
            }
            if system::SYSTEM_MODULES.iter()
                .any(|m| m.eq_ignore_ascii_case(&name))
                && loader_cfg_bool("loader_protect_system")
            {
                edit(&msg, &loader::loader_str(&lang, "system_module_update_attempt",
                    &[("module_name", &name)])).await;
                return;
            }
            let entry = match resolve_module_entry(&st, &name) {
                ResolveModule::Found(entry) => entry,
                ResolveModule::Ambiguous(stems) => {
                    edit(&msg, &format!(
                        "{} <b>Module <code>{}</code> is ambiguous: {}</b>",
                        loader::emoji("warning"), esc(&name),
                        esc(&stems.join(", ")))).await;
                    return;
                }
                ResolveModule::NotFound => {
                    edit(&msg, &loader::loader_str(&lang, "module_not_found_um",
                        &[("module_name", &name)])).await;
                    return;
                }
            };
            let display = entry.names.last()
                .cloned().unwrap_or_else(|| entry.stem.clone());
            let Some(path) = &entry.file else {
                edit(&msg, &loader::loader_str(&lang, "module_file_not_found", &[])).await;
                return;
            };
            if !path.exists() {
                edit(&msg, &loader::loader_str(&lang, "module_file_not_found", &[])).await;
                return;
            }
            edit(&msg, &loader::loader_str(&lang, "reloading",
                &[("module_name", &display)])).await;
            let source = std::fs::read_to_string(path).unwrap_or_default();
            let dependencies = loader::parse_requires(&source);
            if !dependencies.is_empty() {
                let deps_list = dependencies.iter()
                    .map(|d| format!("{} {d}", loader::emoji("lib")))
                    .collect::<Vec<_>>().join("\n");
                edit(&msg, &loader::loader_str(&lang, "installing_deps",
                    &[("deps_list", &deps_list)])).await;
            }
            match &st.py {
                Some(py) => match py.reload().await {
                    Ok(_) => {
                        sync_man_meta(&st);
                        let errors = py.load_errors();
                        let failed = errors.iter().any(|e| {
                            e.starts_with(&format!("{}.py", entry.stem))
                        });
                        if failed {
                            edit(&msg, &loader::loader_str(&lang, "reload_error", &[])).await;
                        } else {
                            let cmds: Vec<String> = commands_with_docs(
                                &st, &entry.stem, &source, &lang)
                                .iter().filter(|c| c.3 == "command")
                                .map(|c| format!(
                                    "<code>{prefix}{}</code>", c.0))
                                .collect();
                            let cmd_text = if cmds.is_empty() {
                                loader::loader_str(&lang, "no_commands", &[])
                            } else {
                                format!("{} {}",
                                    loader::emoji("crystal"),
                                    cmds.join(", "))
                            };
                            edit(&msg, &loader::loader_str(&lang, "reload_success", &[
                                    ("module_name", &display),
                                    ("emoji", loader::random_kaomoji()),
                                    ("cmd_text", &cmd_text),
                                ])).await;
                        }
                    }
                    Err(_) => {
                        edit(&msg, &loader::loader_str(&lang, "reload_error", &[])).await;
                    }
                },
                None => {
                    edit(&msg, &loader::loader_str(&lang, "reload_error",
                                                    &[])).await;
                }
            }
        }
        "freezing" => {
            let usage = tg("5465132703458270101", "🗯");
            if args.trim().is_empty() {
                edit(&msg, &format!("{usage} {}: {prefix}freezing [{}]",
                    &system::tester_str(&lang, "freezing_usage"),
                    if lang == "uk" { "секунди" }
                    else if lang == "ru" { "секунды" } else { "seconds" })).await;
                return;
            }
            let secs: u64 = match args.trim().parse() {
                Ok(n) => n,
                Err(_) => {
                    edit(&msg, &format!("{usage} {}",
                        &system::tester_str(&lang, "freezing_number"))).await;
                    return;
                }
            };
            if !(1..=60).contains(&secs) {
                edit(&msg, &format!("{usage} {}",
                        &system::tester_str(&lang, "freezing_range"))).await;
                return;
            }
            edit(&msg, &format!("{} {} {secs} {}...",
                tg("5404728536810398694", "🧊"),
                &system::tester_str(&lang, "freezing_start"),
                &system::tester_str(&lang, "seconds_word"))).await;
            *st.frozen_until.lock().await =
                Some(Instant::now() + Duration::from_secs(secs));
            tokio::time::sleep(Duration::from_secs(secs)).await;
            *st.frozen_until.lock().await = None;
            edit(&msg, &format!("{} {} {secs} {}",
                tg("5454096630372379732", "☑️"),
                &system::tester_str(&lang, "freezing_done"),
                &system::tester_str(&lang, "seconds_word"))).await;
        }
        "restart" => {
            // updates.py: blockquote telescope + <i>restarting</i>,
            // wordmark only with Premium, else plain MCUB.
            let mcub = "RCUB".to_string();
            let text = if lang == "ru" {
                format!("<blockquote>{} <i>Твой <b>{mcub}</b> перезагружается...</i></blockquote>",
                    tg("5346022209389372742", "🤔"))
            } else {
                format!("<blockquote>{} <i>Your <b>{mcub}</b> is restarting...</i></blockquote>",
                    tg("5346022209389372742", "🤔"))
            };
            edit(&msg, &text).await;
            write_restart_context(msg.peer_id().bot_api_dialog_id().unwrap_or(0), msg.id());
            inline::kill_bot_api_children();
            std::process::exit(42);
        }
        "stop" => {
            let mcub = "RCUB".to_string();
            let kaomoji = ["ಠ_ಠ", "( ཀ ʖ̯ ཀ)", "(◕‿◕✿)", "(つ･･)つ", "༼つ◕_◕༽つ",
                "(•_•)", "☜(ﾟヮﾟ☜)", "(☞ﾟヮﾟ)☞", "ʕ•ᴥ•ʔ", "(づ￣ ³￣)づ", ">_<", "0_o"]
                [(std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos() as usize).unwrap_or(0)) % 12];
            let text = if lang == "ru" {
                format!("{} <b>Твой <i>{mcub}</i> останавливается...</b> {kaomoji}",
                    tg("5372892693024218813", "🧲"))
            } else {
                format!("{} <b>Your <i>{mcub}</i> is stopping...</b> {kaomoji}",
                    tg("5372892693024218813", "🧲"))
            };
            edit(&msg, &text).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            inline::kill_bot_api_children();
            std::process::exit(0);
        }
        "clearcache" => clear_cmd(&msg, &st, "cache", &args, &prefix, &lang).await,
        "clearmodules" => clear_cmd(&msg, &st, "modules", &args, &prefix, &lang).await,
        "cleardb" => clear_cmd(&msg, &st, "db", &args, &prefix, &lang).await,
        _ => {
            if let Some(py) = &st.py {
                let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
                let sender_id = msg.sender_id().and_then(|p| p.bare_id()).unwrap_or(0);
                if let Some(outputs) = py
                    .dispatch_full_extra(&name, &args, &text, chat_id, sender_id,
                                         msg.id() as i64, message_json(&msg))
                    .await
                {
                    if !outputs.is_empty() || py.commands().iter().any(|c| c == &name) {
                        render_py_outputs(&client, &msg, &st, outputs).await;
                        return;
                    }
                }
            }
            if COMMANDS.iter().any(|c| c.name == name) {
                edit(&msg, &format!("⚠️ <code>{}{}</code> is registered in RCUB, handler is being ported file-by-file (see PARITY.md)", prefix, name)).await;
            } else {
                // Unhandled: an edit into a real command may still run.
                st.dedup_unmark(chat_id, msg.id()).await;
            }
        }
    }
}
fn shell_quote(s: &str) -> String { format!("'{}'", s.replace('\'', "'\\''")) }

/// May a non-owner (admin/sudo) run this whole message? EVERY
/// pipeline segment is checked, not just the first command
/// (audit_full/15 #1: `.ping | .addsudo <id>` used to pass the
/// first-command check and then run as owner). Alias expansion is
/// re-checked too: an alias target (or $args) that smuggles in a
/// `| .addsudo` segment is denied even though today's dispatcher
/// does not re-parse expanded args.
fn guest_command_allowed(
    text: &str,
    prefix: &str,
    aliases: &HashMap<String, String>,
    role: &str,
    chat_kind: &str,
    rules: &[system::Rule],
) -> bool {
    fn segment_names(
        text: &str,
        prefix: &str,
        aliases: &HashMap<String, String>,
        depth: usize,
        out: &mut Vec<String>,
    ) {
        let segments: Vec<String> = if system::is_pipeline(text, prefix) {
            system::parse_pipeline(text)
                .into_iter()
                .map(|(_, seg)| seg)
                .collect()
        } else {
            vec![text.to_string()]
        };
        for seg in segments {
            let seg = seg.trim().trim_start_matches(prefix);
            let mut parts = seg.splitn(2, char::is_whitespace);
            let raw_name = parts.next().unwrap_or("").to_lowercase();
            let raw_args = parts.next().unwrap_or("").trim().to_string();
            if raw_name.is_empty() {
                continue;
            }
            let (name, args) = resolve_alias(&raw_name, &raw_args, aliases);
            out.push(name.clone());
            if depth < 2 {
                let expanded = format!("{prefix}{name} {args}");
                if system::is_pipeline(&expanded, prefix) {
                    segment_names(&expanded, prefix, aliases, depth + 1, out);
                }
            }
        }
    }
    let mut names = Vec::new();
    segment_names(text, prefix, aliases, 0, &mut names);
    !names.is_empty()
        && names.iter().all(|name| {
            system::is_allow(
                role,
                &format!("userbot:{name}"),
                chat_kind,
                rules,
                now_unix(),
            )
        })
}

/// Incoming message from someone who is not the owner.
///
/// Security: an ordinary incoming message NEVER runs guest commands
/// (`guest:t` shell included) just because the name is registered.
/// Only admin/sudo senders may run userbot commands, gated by
/// `system::is_allow("userbot:<cmd>")` with tsec rules; the command is
/// copied as an owner message and the copy is edited by the handler,
/// like the original dispatcher. Everyone else only reaches watchers.
/// Prefixes an admin/sudo sender may command with: their personal
/// owner_prefixes entry (setprefix <symbol> <id>, original
/// get_prefix_for_sender) and the global command_prefix. The
/// dispatcher used to check only the global one, so a sudo with a
/// personal prefix wrote "!ping" into the group and nothing
/// happened; accepting both keeps the role/is_allow gate as the
/// only security boundary.
fn sender_prefixes(
    owner_prefixes: Option<&serde_json::Value>,
    sender: i64,
    global: &str,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(personal) = owner_prefixes
        .and_then(|o| o.get(sender.to_string()))
        .and_then(|v| v.as_str())
        .filter(|p| !p.is_empty())
    {
        out.push(personal.to_string());
    }
    if !global.is_empty() && !out.iter().any(|p| p == global) {
        out.push(global.to_string());
    }
    out
}

/// The prefix `text` actually starts with (longest match wins when
/// one candidate is a prefix of the other).
fn matched_prefix<'a>(text: &str, candidates: &'a [String]) -> Option<&'a str> {
    candidates.iter()
        .map(|p| p.as_str())
        .filter(|p| text.starts_with(p))
        .max_by_key(|p| p.len())
}

/// Rewrite a command written with a personal prefix into the
/// global prefix the owner path dispatches on, pipeline segments
/// included (".ping | .ping" shape preserved).
fn normalize_command_prefix(text: &str, from: &str, to: &str) -> String {
    if from == to {
        return text.to_string();
    }
    if system::is_pipeline(text, from) {
        let mut out = String::new();
        for (op, seg) in system::parse_pipeline(text) {
            if !op.is_empty() {
                out.push_str(&format!(" {op} "));
            }
            let seg = seg.trim();
            match seg.strip_prefix(from) {
                Some(rest) => out.push_str(&format!("{to}{rest}")),
                None => out.push_str(seg),
            }
        }
        return out;
    }
    match text.strip_prefix(from) {
        Some(rest) => format!("{to}{rest}"),
        None => text.to_string(),
    }
}

/// Cheap gate for incoming text: proceed to the fresh config
/// check only when the text can be a command. A personal prefix
/// may be alphanumeric ("w" for a sudo: "wman"/"wping" in a group
/// and in PM silently died here because the gate only let
/// symbol-led text through when the in-memory owner_prefixes
/// lagged config.json). Known-command shape after any single
/// leading char, a known privileged sender, an in-memory prefix
/// match or a symbol-led text all proceed; ordinary words do not.
fn guest_cheap_gate(
    text: &str,
    mem_prefixes: &[String],
    privileged_mem: bool,
    known_command: impl Fn(&str) -> bool,
) -> bool {
    if matched_prefix(text, mem_prefixes).is_some() {
        return true;
    }
    let mut chars = text.chars();
    let Some(first) = chars.next() else { return false };
    if !first.is_alphanumeric() && !first.is_whitespace() {
        return true;
    }
    if privileged_mem {
        return true;
    }
    let rest = chars.as_str();
    let name = rest.split_whitespace().next().unwrap_or("")
        .to_ascii_lowercase();
    !name.is_empty() && known_command(&name)
}

async fn handle_guest(client: Client, msg: Message, st: Arc<State>, edited: bool) {
    let text = msg.text().to_string();
    if !edited {
        spawn_watcher(client.clone(), msg.clone(), Arc::clone(&st), false);
    }
    if msg.via_bot_id().is_some() {
        return;
    }
    let sender = msg.sender_id().and_then(|p| p.bare_id()).unwrap_or(0);
    // Cheap gate first: ordinary group text must not pay two
    // config.json reads (see guest_cheap_gate: alphanumeric
    // personal prefixes like a sudo's "w" must pass it).
    {
        let (mem, privileged_mem, alias_names) = {
            let c = st.cfg.lock().await;
            (
                sender_prefixes(
                    c.extra.get("owner_prefixes"), sender,
                    &c.command_prefix),
                c.sudo.contains(&sender) || c.admins.contains(&sender),
                c.aliases.keys().cloned().collect::<Vec<_>>(),
            )
        };
        let py_commands = st.py.as_ref()
            .map(|py| py.commands()).unwrap_or_default();
        let known = |name: &str| {
            system::SYSTEM_COMMANDS.contains(&name)
                || BUILTIN_COMMANDS.contains(&name)
                || alias_names.iter().any(|a| a == name)
                || py_commands.iter().any(|c| c == name)
        };
        if !guest_cheap_gate(&text, &mem, privileged_mem, known) {
            return;
        }
    }
    let (role, rules, prefix, _) = st.role_and_rules(sender).await;
    if role != "admin" && role != "sudo" {
        return;
    }
    let (aliases, owner_prefixes) = {
        let c = st.cfg.lock().await;
        (c.aliases.clone(), c.extra.get("owner_prefixes").cloned())
    };
    // Fresh personal prefix from config.json too (setprefix for
    // another user writes there; st.cfg may lag behind).
    let cfg_json = system::load_config_json();
    let owner_prefixes = cfg_json.get("owner_prefixes")
        .map(|v| serde_json::from_str::<serde_json::Value>(&v.stringify())
            .unwrap_or(serde_json::Value::Null))
        .filter(|v| v.is_object())
        .or(owner_prefixes);
    let candidates = sender_prefixes(owner_prefixes.as_ref(), sender, &prefix);
    let Some(active) = matched_prefix(&text, &candidates).map(str::to_string)
    else {
        return;
    };
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let chat_kind = if msg.peer_id().kind() == grammers_session::types::PeerKind::User {
        "pm"
    } else {
        "chat"
    };
    // Chat blacklist/whitelist gate when configured.
    let ids = |key: &str| cfg_json.get(key).map(|v| v.ids()).unwrap_or_default();
    let (allowed, reason) = system::chat_allowed(
        sender, chat_id,
        &ids("allowed_chats"), &ids("ignored_chats"), &ids("blacklisted_users"),
    );
    if !allowed {
        let _ = reason;
        return;
    }
    // Every pipeline segment, after alias resolution (15 #1).
    if !guest_command_allowed(&text, &active, &aliases, &role, chat_kind, &rules) {
        return;
    }
    st.freeze_gate().await;
    if !st.dedup_mark(chat_id, msg.id(), &text).await {
        return;
    }
    if api_gate("SendMessage").is_err() {
        return;
    }
    // Owner copy, normalized to the global prefix and keeping the
    // original reply target (a bare .addsudo/.id/module command by
    // reply used to lose it in the copy and answer with usage).
    // The copy is our own outgoing message: Telegram answers it
    // with updateShortSentMessage, not a NewMessage update, so the
    // old "wait 3 s for the update, then run a reduced shim" path
    // was the only one that ever ran -- and the shim knew only
    // py/system/man/ping, leaving every other command as a bare
    // ".cmd" copy in the group. Claim the copy id in dedup at once
    // and run the full owner path on it; if a NewMessage update
    // for the copy does arrive, dedup makes it a no-op, so the
    // command still runs exactly once.
    let copy_text = normalize_command_prefix(&text, &active, &prefix);
    let reply_id = msg.reply_to_message_id();
    let make_input = || {
        let mut input = InputMessage::new().text(copy_text.clone());
        if let Some(reply_id) = reply_id {
            input = input.reply_to(Some(reply_id));
        }
        input
    };
    // Cached ref with access hash, not ambient (PEER_ID_INVALID);
    // on a stale hash retry once with a fresh dialog ref.
    let peer_ref = cached_message_peer_ref(&msg).await;
    let mut sent = client.send_message(peer_ref, make_input()).await;
    if sent.as_ref().is_err_and(|e| e.to_string().contains("PEER_ID_INVALID")) {
        if let Some(fresh) = dialog_peer_ref(&client, msg.peer_id()).await {
            sent = client.send_message(fresh, make_input()).await;
        }
    }
    match sent {
        Ok(copy) => {
            let copy_id = copy.id();
            tokio::spawn(async move {
                if st.dedup_mark(chat_id, copy_id, &copy_text).await {
                    handle_copy(client, copy, st, sender).await;
                }
            });
        }
        Err(e) => println!(" [guest] copy failed: {e}"),
    }
}

/// Run the full owner command path on an owner-sent copy message
/// (admin/sudo incoming commands), after re-checking the sender's
/// role and every pipeline segment at dispatch time. The copy text
/// is already normalized to the global prefix by handle_guest;
/// dedup was claimed by the caller, hence dedup_exempt.
async fn handle_copy(
    client: Client,
    copy: Message,
    st: Arc<State>,
    sender: i64,
) {
    let text = copy.text().to_string();
    let aliases = st.cfg.lock().await.aliases.clone();
    // Second gate (audit_full/15 #1): rights may have changed
    // while the copy was in flight, and a future caller must not
    // be able to skip handle_guest's check. Admin stays barred
    // from security management, sudo from .sec (is_allow).
    let (role, rules, prefix, _) = st.role_and_rules(sender).await;
    if role != "admin" && role != "sudo" {
        return;
    }
    if !text.starts_with(&prefix) {
        return;
    }
    let chat_kind = if copy.peer_id().kind() == grammers_session::types::PeerKind::User {
        "pm"
    } else {
        "chat"
    };
    if !guest_command_allowed(&text, &prefix, &aliases, &role, chat_kind, &rules) {
        return;
    }
    handle(client, copy, st, false, true).await;
}

fn dispatch_message(
    client: Client,
    msg: grammers_client::update::Message,
    st: Arc<State>,
    edited: bool,
) {
    let msg = msg.into_inner();
    // Guest answer posted by our inline bot: map (chat, message) ->
    // command so a reply to it re-runs the command (follow-up).
    if !edited {
        if let Some(via) = msg.via_bot_id() {
            let st2 = Arc::clone(&st);
            let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
            let message_id = msg.id() as i64;
            tokio::spawn(async move {
                if *st2.bot_id.lock().await != Some(via) {
                    return;
                }
                let mut pending = st2.guest_pending.lock().await;
                pending.retain(|(_, _, at)| at.elapsed() < Duration::from_secs(3600));
                if let Some(pos) = pending.iter().position(|(c, _, _)| *c == chat_id) {
                    let (_, cmd, _) = pending.remove(pos);
                    st2.guest_followup.lock().await
                        .insert((chat_id, message_id), (cmd, Instant::now()));
                }
            });
        }
    }
    if !edited {
        // Inline-temp/fcfg article cleanup ("This message will be
        // deleted!"), in parallel with everything else.
        spawn_btn_cleanup(msg.clone(), Arc::clone(&st));
    }
    let is_owner = msg.outgoing() || msg.sender_id() == Some(st.me_id);
    if is_owner {
        tokio::spawn(async move { handle(client, msg, st, edited, false).await; });
    } else {
        tokio::spawn(async move { handle_guest(client, msg, st, edited).await; });
    }
}

fn gradient_block(text: &str) -> String {
    let stops = [(200u8,0u8,0u8),(230,60,0),(255,140,0),(220,220,220)];
    let total = text.chars().filter(|c| *c != '\n').count().max(1);
    let mut out = String::new(); let mut i = 0usize;
    for c in text.chars() {
        if c == '\n' { out.push_str("\x1b[0m\n"); continue; }
        let t = i as f64 / total as f64 * (stops.len() - 1) as f64;
        let k = (t.floor() as usize).min(stops.len() - 2);
        let f = t - k as f64;
        let mix = |a: u8, b: u8| (a as f64 + (b as f64 - a as f64) * f).round() as u8;
        out.push_str(&format!("\x1b[1m\x1b[38;2;{};{};{}m{}", mix(stops[k].0, stops[k+1].0), mix(stops[k].1, stops[k+1].1), mix(stops[k].2, stops[k+1].2), c));
        i += 1;
    }
    out.push_str("\x1b[0m"); out
}
/// Hotaru is loader compat (.im / sidecar), not a user module.
/// Remove the legacy auto-installed HotaruMCUB.py from
/// modules_loaded/ so it stops showing up as a module and stealing
/// command registrations. Only files carrying the old builtin
/// marker are deleted.
fn remove_legacy_hotaru_module() {
    let dest = modules_dir().join("HotaruMCUB.py");
    if let Ok(current) = std::fs::read_to_string(&dest) {
        if current.contains("HotaruMCUB")
            && (current.contains("Capability Consent")
                || current.contains("class Hotaru"))
        {
            let _ = std::fs::remove_file(&dest);
        }
    }
}
fn write_restart_context(chat_id: i64, msg_id: i32) {
    let ts = unix_now_f64();
    // A plain .restart must not resurrect a stale .update checklist.
    let _ = std::fs::remove_file(".rcub-update-restart.html");
    let _ = std::fs::write("restart.tmp", format!("{chat_id},{msg_id},{ts:.3}"));
}

/// .update restart context: same restart.tmp plus the final update
/// checklist, so after the reboot that SAME message becomes
/// "Restart successful! Current version: ..." instead of the
/// generic fully-loaded text.
fn write_update_restart_context(chat_id: i64, msg_id: i32, checklist_html: &str) {
    let ts = unix_now_f64();
    let _ = std::fs::write(".rcub-update-restart.html", checklist_html);
    let _ = std::fs::write(
        "restart.tmp", format!("{chat_id},{msg_id},{ts:.3},update"));
}

/// .update / .updates / .checkupdate with a live process: the
/// blocking system handler runs in spawn_blocking and emits every
/// real stage (checking -> downloading -> SHA256 -> unpacking ->
/// installing -> restarting); each stage edits the same message,
/// so the whole process is visible, not only the final text.
async fn update_cmd_main(
    msg: &Message, name: &str, args: &str, prefix: &str, lang: &str,
) {
    let (tx, mut rx) =
        tokio::sync::mpsc::unbounded_channel::<system::UpdateEvent>();
    let (name, args, prefix, lang) = (
        name.to_string(), args.to_string(),
        prefix.to_string(), lang.to_string());
    let mut task = tokio::task::spawn_blocking(move || {
        system::set_update_progress(Some(std::sync::Arc::new(
            move |event| {
                let _ = tx.send(event);
            })));
        let out = system::handle_system(&name, &args, &prefix, &lang);
        system::set_update_progress(None);
        out
    });
    let mut last = String::new();
    let mut pending: Option<String> = None;
    let mut last_edit: Option<std::time::Instant> = None;
    let mut restart_text: Option<String> = None;
    let mut final_text: Option<String> = None;
    // No edit spam: progress edits are coalesced -- at most one
    // edit per 2 s, intermediate stages collapse into the latest
    // text. The first stage and the final text always edit at
    // once, and every edit is without link preview.
    loop {
        tokio::select! {
            event = rx.recv() => match event {
                Some(system::UpdateEvent::Progress(text)) => {
                    if text != last {
                        pending = Some(text);
                    }
                }
                Some(system::UpdateEvent::RestartScheduled(text)) => {
                    restart_text = Some(text);
                }
                None => break,
            },
            result = &mut task => {
                final_text = result.ok().flatten();
                break;
            },
            _ = tokio::time::sleep(std::time::Duration::from_millis(250)),
                if pending.is_some() => {}
        }
        let due = last_edit
            .map(|t| t.elapsed() >= std::time::Duration::from_secs(2))
            .unwrap_or(true);
        if due {
            if let Some(text) = pending.take() {
                if text != last {
                    edit_no_preview(msg, &text).await;
                    last = text;
                    last_edit = Some(std::time::Instant::now());
                }
            }
        }
    }
    // Drain events emitted just before the handler returned,
    // keeping only the latest progress text (one final edit).
    while let Ok(event) = rx.try_recv() {
        match event {
            system::UpdateEvent::Progress(text) => {
                if text != last {
                    pending = Some(text);
                }
            }
            system::UpdateEvent::RestartScheduled(text) => {
                restart_text = Some(text);
            }
        }
    }
    if let Some(text) = final_text {
        pending = Some(text);
    }
    if let Some(text) = pending.take() {
        if text != last {
            edit_no_preview(msg, &text).await;
            last = text;
        }
    }
    if let Some(checklist) = restart_text {
        // Persist BEFORE the scheduled exit(42) fires (3 s grace):
        // after reboot this same message shows the restart result.
        write_update_restart_context(
            msg.peer_id().bot_api_dialog_id().unwrap_or(0),
            msg.id(),
            &checklist,
        );
        let _ = last;
    }
}
fn unix_now_f64() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64()).unwrap_or(0.0)
}
static BOOT_UNIX: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static MODULES_START_UNIX: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static MODULES_END_UNIX: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn stamp_unix(slot: &std::sync::atomic::AtomicU64) {
    slot.store((unix_now_f64() * 1000.0) as u64, std::sync::atomic::Ordering::Relaxed);
}
fn stamp_secs(slot: &std::sync::atomic::AtomicU64) -> f64 {
    slot.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1000.0
}
async fn async_main() -> R<()> {
    stamp_unix(&BOOT_UNIX);
    println!(" [booting]: \x1b[90m=>\x1b[0m Load \x1b[97m\x1b[1mmodule:standard\x1b[0m\n");
    let mut cfg = load_config()?;
    // Web setup wizard BEFORE auth (original web_panel.setup): when
    // the config is still the placeholder or there is no session yet,
    // block on the wizard, then reload the config it wrote. The
    // returned handle keeps the panel alive for the whole run.
    // Escape hatch: RCUB_NO_WEB=1 / MCUB_NO_WEB=1.
    let web_token = cfg.web_panel_token.clone()
        .or_else(|| std::env::var("RCUB_WEB_TOKEN").ok());
    let mut web_handle: Option<web::WebPanelHandle> = None;
    if !web::web_disabled() && web::needs_setup() {
        let addr = web::default_web_addr();
        
        match web::run_setup_wizard_until_complete(addr, web_token.clone()).await {
            Ok(handle) => {
                web_handle = Some(handle);
                cfg = load_config()?;
            }
            Err(e) => {
                eprintln!(" [booting]: setup wizard failed ({e}); console auth");
            }
        }
    }
    if config_is_placeholder(&cfg) {
        if !cfg_path().exists() {
            save_config(&cfg);
        }
        println!(" [booting]: config.json is the placeholder: fill api_id/api_hash/phone,                   put an MCUB config in ~/MCUB-fork or ~/.MCUB, or enable the web wizard, then restart");
        std::process::exit(0);
    }
    let session_file = std::env::var("RCUB_SESSION").unwrap_or_else(|_| "rcub.session".into());
    let session = Arc::new(SqliteSession::open(&session_file).await?);
    // connection_params carries the config proxy (socks5), flood-sleep
    // threshold, retries and app version; SenderPool::new ignored it.
    let cfg_json = serde_json::to_value(&cfg).unwrap_or_else(|_| serde_json::json!({}));
    let SenderPool { runner, updates, handle: pool_handle } =
        SenderPool::with_configuration(Arc::clone(&session), cfg.api_id as i32, web::connection_params(&cfg_json));
    let client = Client::new(pool_handle.clone());
    let mut pool = tokio::spawn(runner.run());
    // Modules load in parallel with connect/auth: sidecar spawn +
    // Python imports + module exec used to sit idle behind
    // is_authorized+get_me roundtrips. Client actions from module
    // on_load queue on the pool until connected; get_me is cached
    // into ctx as soon as auth lands.
    std::env::set_var("RCUB_PREFIX", &cfg.command_prefix);
    std::env::set_var("RCUB_LANG", &cfg.language);
    let cfg_owner_id = cfg.extra.get("owner_id")
        .and_then(|v| v.as_i64()).unwrap_or(0);
    if cfg_owner_id > 0 {
        std::env::set_var("RCUB_OWNER_ID", cfg_owner_id.to_string());
    }
    if let Some(name) = &cfg.inline_bot_username {
        std::env::set_var("RCUB_INLINE_BOT_USERNAME", name);
    }
    let ctx = Arc::new(ActionCtx {
        session: Arc::clone(&session),
        premium: std::sync::atomic::AtomicBool::new(false),
        owner_id: std::sync::atomic::AtomicI64::new(cfg_owner_id),
        me_json: tokio::sync::Mutex::new(None),
        bot_username: tokio::sync::Mutex::new(
            cfg.inline_bot_username.clone()),
        uploaded: tokio::sync::Mutex::new(HashMap::new()),
    });
    let handler: pymodules::ActionHandler = {
        let action_client = client.clone();
        let action_ctx = Arc::clone(&ctx);
        Arc::new(move |action| {
            let client = action_client.clone();
            let ctx = Arc::clone(&action_ctx);
            Box::pin(execute_py_action(client, ctx, action))
        })
    };
    // Inline bot starts NOW, in parallel with auth+modules: after
    // .restart the form poller used to start only after modules,
    // web panel and provisioning, on top of the orphaned-curl 409
    // window — forms looked dead. Persisted forms are answered
    // from the store immediately; events queue for the handler.
    let inline_shared = Arc::new(
        inline::InlineShared::with_owner(cfg_owner_id));
    for id in cfg.admins.iter().chain(cfg.sudo.iter()) {
        inline_shared.add_admin(*id);
    }
    inline_shared.set_bot_username(cfg.inline_bot_username.clone());
    // Unbounded: the poller starts before modules/auth and the
    // receiver only drains once State exists; a bounded channel
    // filled by a replayed batch / 409 errors blocked the polling
    // loop itself (it answers form queries inline), so forms died
    // after restart while the log stayed quiet.
    let mut inline_rx: Option<
        tokio::sync::mpsc::UnboundedReceiver<inline::InlineEvent>> = None;
    if let Some(token) = cfg.inline_bot_token.clone() {
        {
            let shared = Arc::clone(&inline_shared);
            let (api_id, api_hash) = (cfg.api_id, cfg.api_hash.clone());
            let bot_token = token.clone();
            let bot_session_file = std::env::var("RCUB_BOT_SESSION")
                .unwrap_or_else(|_| format!("{session_file}.inline-bot"));
            let cfg_json = serde_json::to_value(&cfg)
                .unwrap_or_else(|_| json!({}));
            tokio::spawn(async move {
                // Bounded: a locked/corrupt bot session file (another
                // instance still holding it) must fail loudly into
                // the plain fallback, not hang this task silently
                // with bot_client never set.
                let opened = tokio::time::timeout(
                    Duration::from_secs(10),
                    SqliteSession::open(&bot_session_file),
                )
                .await;
                let session = match opened {
                    Ok(Ok(session)) => Arc::new(session),
                    Ok(Err(e)) => {
                        eprintln!(" [inline] MTProto bot session open failed ({e}); rich forms will use plain fallback");
                        return;
                    }
                    Err(_) => {
                        eprintln!(" [inline] MTProto bot session open timed out after 10s (locked by another instance?); rich forms will use plain fallback");
                        return;
                    }
                };
                let SenderPool { runner, updates, handle } =
                    SenderPool::with_configuration(
                        Arc::clone(&session), api_id as i32,
                        web::connection_params(&cfg_json));
                let bot_client = Client::new(handle);
                tokio::spawn(runner.run());
                tokio::spawn(async move {
                    let mut updates = updates;
                    while updates.recv().await.is_some() {}
                });
                // Bounded for the same reason: grammers invokes have
                // no deadline, a wedged bot pool after restart hung
                // here forever and rich answers silently fell back.
                let auth_client = bot_client.clone();
                let auth = tokio::time::timeout(
                    Duration::from_secs(30),
                    async move {
                        match auth_client.is_authorized().await {
                            Ok(true) => Ok(()),
                            Ok(false) => auth_client
                                .bot_sign_in(&bot_token, &api_hash)
                                .await
                                .map(|_| ())
                                .map_err(|e| format!("sign-in failed ({e})")),
                            Err(e) => Err(format!("auth check failed ({e})")),
                        }
                    },
                )
                .await;
                match auth {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        eprintln!(" [inline] MTProto bot {e}; rich forms will use plain fallback");
                        return;
                    }
                    Err(_) => {
                        eprintln!(" [inline] MTProto bot auth timed out after 30s; rich forms will use plain fallback");
                        return;
                    }
                }
                shared.set_bot_client(bot_client);
            });
        }
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<inline::InlineEvent>();
        inline_rx = Some(rx);
        let shared = Arc::clone(&inline_shared);
        let uname = cfg.inline_bot_username.clone();
        tokio::spawn(async move {
            let _ = inline::run_inline_bot_shared(
                token, uname, tx, shared).await;
        });
    }
    stamp_unix(&MODULES_START_UNIX);
    // One modules dir for sidecar/web/system: create it before the
    // sidecar resolves its load dir (missing dir used to mean CWD).
    let modules_dir = ensure_modules_dir();
    std::env::set_var("RCUB_MODULES_DIR", &modules_dir);
    remove_legacy_hotaru_module();
    let py_task = tokio::spawn(async move {
        let result =
            pymodules::PyModules::start_with_handler(".", Some(handler)).await;
        stamp_unix(&MODULES_END_UNIX);
        result
    });
    // get_me first: is_authorized+get_me was two roundtrips; a live
    // session answers get_me directly, login flow only on failure.
    let me = match client.get_me().await {
        Ok(me) => me,
        Err(_) => {
            if !client.is_authorized().await? {
                let phone = cfg.phone.clone()
                    .filter(|p| !p.is_empty())
                    .unwrap_or_else(|| prompt("Phone: "));
                let token = client
                    .request_login_code(&phone, &cfg.api_hash).await?;
                let code = prompt("Code: ");
                match client.sign_in(&token, &code).await {
                    Ok(_) => {}
                    Err(grammers_client::SignInError::PasswordRequired(pw)) => {
                        let password = prompt("2FA password: ");
                        client.check_password(pw, &password).await?;
                    }
                    Err(e) => return Err(Box::new(e)),
                }
            }
            client.get_me().await?
        }
    };
    let premium = match &me.raw {
        grammers_tl_types::enums::User::User(t) => t.premium,
        _ => false,
    };
    OWNER_PREMIUM.store(premium, std::sync::atomic::Ordering::Relaxed);
    ctx.premium.store(premium, std::sync::atomic::Ordering::Relaxed);
    ctx.owner_id.store(me.id().bare_id().unwrap_or(0),
                       std::sync::atomic::Ordering::Relaxed);
    *ctx.me_json.lock().await =
        Some(entity_json_peer(&Peer::User(me.clone())));
    inline_shared.set_owner(me.id().bare_id().unwrap_or(0));
    web::set_telegram_client(client.clone());
    println!(" [booting]: Kernel: <core.kernel.standard.Kernel object at {:p}>", &cfg);
    println!(" [booting]: Booting with args: Namespace(no_web=False, proxy_web='', port=8080, host='127.0.0.1', core=None, set_default_core=None, clear_default_core=False, test_backend=False)");
    std::env::set_var("RCUB_OWNER_ID",
                      me.id().bare_id().unwrap_or(0).to_string());
    if let Some(owner_id) = me.id().bare_id().filter(|id| *id > 0) {
        if cfg.extra.get("owner_id").and_then(|v| v.as_i64())
            != Some(owner_id)
        {
            cfg.extra.insert("owner_id".into(),
                serde_json::Value::from(owner_id));
            save_config(&cfg);
        }
    }
    let py = match py_task.await {
        Ok(Ok(p)) => Some(Arc::new(p)),
        Ok(Err(e)) => {
            eprintln!("[WARNING] kernel: python modules off: {e}");
            None
        }
        Err(e) => {
            eprintln!("[WARNING] kernel: python modules off: {e}");
            None
        }
    };
    if web_handle.is_none() && !web::web_disabled() {
        if let Some(token) = web_token.clone() {
            // Panel bind must not delay forms/commands after restart.
            let addr = web::default_web_addr();
            tokio::spawn(async move {
                match web::start_web_panel(addr, Some(token)).await {
                    Ok(handle) => {
                        // Keep the handle (and its task) alive.
                        std::future::pending::<()>().await;
                        drop(handle);
                    }
                    Err(e) => eprintln!(" [booting]: web panel failed: {e}"),
                }
            });
        }
    }
    let _ = &web_handle;
    if cfg.inline_bot_token.is_none() && std::env::var("RCUB_NO_INLINE_PROVISION").is_err() {
        let opts = inline::ProvisionOptions { username: cfg.inline_bot_username.clone(), ..Default::default() };
        let res = inline::provision_bot(Some(&client), opts).await;
        if res.success {
            cfg.inline_bot_token = res.token.clone();
            cfg.inline_bot_username = res.username.clone();
            save_config(&cfg);
            
        } else {
            println!(" [booting]: inline bot provision failed: {}", res.message);
        }
    }
    *ctx.bot_username.lock().await = cfg.inline_bot_username.clone();
    let inline_token = cfg.inline_bot_token.clone();
    let inline_uname = cfg.inline_bot_username.clone();
    inline_shared.set_bot_username(inline_uname.clone());
    if inline_rx.is_none() {
        // Token arrived via provisioning above: start polling now.
        if let Some(token) = inline_token.clone() {
            let (tx, rx) =
                tokio::sync::mpsc::unbounded_channel::<inline::InlineEvent>();
            inline_rx = Some(rx);
            let shared = Arc::clone(&inline_shared);
            let uname = inline_uname.clone();
            tokio::spawn(async move {
                let _ = inline::run_inline_bot_shared(
                    token, uname, tx, shared).await;
            });
        }
    }
    let st = Arc::new(State {
        cfg: tokio::sync::Mutex::new(cfg),
        start: Instant::now(),
        me_id: me.id(),
        client: client.clone(),
        ctx,
        py,
        seen: tokio::sync::Mutex::new(HashMap::new()),
        inline_shared,
        bot_id: tokio::sync::Mutex::new(None),
        ping_stats: tokio::sync::Mutex::new(None),
        clear_pending: tokio::sync::Mutex::new(HashMap::new()),
        frozen_until: tokio::sync::Mutex::new(None),
        term_slots: tokio::sync::Mutex::new(HashMap::new()),
        dlm_pending: tokio::sync::Mutex::new(HashMap::new()),
        dlm_cache: tokio::sync::Mutex::new(HashMap::new()),
        install_lock: tokio::sync::Mutex::new(()),
        guest_followup: tokio::sync::Mutex::new(HashMap::new()),
        guest_pending: tokio::sync::Mutex::new(Vec::new()),
        guest_exec: tokio::sync::Mutex::new(HashMap::new()),
    });
    if let (Some(token), Some(mut rx)) = (inline_token, inline_rx) {
        let st_inline = Arc::clone(&st);
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                // One task per event: a slow callback must not block
                // every other inline query/callback behind it.
                let token = token.clone();
                let st = Arc::clone(&st_inline);
                tokio::spawn(async move {
                    handle_inline_event(&token, &st, ev).await;
                });
            }
        });
    }
    // healthcheck_interval: raw Ping keepalive (api_protection gated).
    let health_secs = st.cfg.lock().await.healthcheck_interval;
    if health_secs > 0 {
        let hc = client.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(health_secs as u64));
            tick.tick().await;
            loop {
                tick.tick().await;
                if api_gate("Ping").is_ok() {
                    if let Err(e) = hc.invoke(&grammers_tl_types::functions::Ping { ping_id: 2 }).await {
                        eprintln!(" [healthcheck] ping failed: {e}");
                    }
                }
            }
        });
    }
    {
        let (prefix, lang, log_chat) = { let c = st.cfg.lock().await;
            (c.command_prefix.clone(), c.language.clone(),
             c.extra.get("log_chat_id").and_then(Json::as_i64)
                .filter(|id| *id != 0)
                .or_else(|| c.extra.get("module_configs")
                    .and_then(|m| m.get("log_bot"))
                    .and_then(|m| m.get("chat_id"))
                    .and_then(Json::as_i64).filter(|id| *id != 0))) };
        let banner = format!("\n ____    ____ _   _ ____\n|  _ \\  / ___| | | | __ )\n| |_) |  |   | | | |  _ \\ \n|  _ <   |___| |_| | |_) |\n|_| \\_\\ \\____|\\___/|____/\nKernel loaded.\n\n\u{2022} Version: {VERSION}\n\u{2022} Prefix: {prefix}\n");
        println!("{}", gradient_block(&banner));
        if let Some(py) = &st.py {
            let errs = py.load_errors();
            if !errs.is_empty() {
                let names: Vec<String> = errs.iter().map(|e| e.split(": ").next().unwrap_or(e).to_string()).collect();
                println!("\x1b[1m\x1b[91m\u{2022} Module load errors: {}\n- {}\x1b[0m", errs.len(), names.join("\n- "));
            }
        }
        if let Ok(raw) = std::fs::read_to_string("restart.tmp") {
            let _ = std::fs::remove_file("restart.tmp");
            let parts: Vec<&str> = raw.trim().split(',').collect();
            if parts.len() >= 2 {
                if let (Ok(chat_id), Ok(msg_id)) = (parts[0].parse::<i64>(), parts[1].parse::<i32>()) {
                    let restart_ts: f64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0.0);
                    let modules_start = stamp_secs(&MODULES_START_UNIX);
                    let modules_end = stamp_secs(&MODULES_END_UNIX);
                    let kernel_s = if restart_ts > 0.0 && modules_start > restart_ts {
                        ((modules_start - restart_ts) * 100.0).round() / 100.0
                    } else { 0.0 };
                    let mod_s = if modules_end > modules_start {
                        ((modules_end - modules_start) * 100.0).round() / 100.0
                    } else { 0.0 };
                    let load_errs: Vec<String> = st.py.as_ref()
                        .map(|py| py.load_errors()).unwrap_or_default();
                    // .update restart: the same message keeps its
                    // update checklist and ends with "Restart
                    // successful! Current version: ..." -- never
                    // overwritten by the generic fully-loaded text.
                    let update_checklist =
                        if parts.get(3) == Some(&"update") {
                            let saved = std::fs::read_to_string(
                                ".rcub-update-restart.html")
                                .unwrap_or_default();
                            let _ = std::fs::remove_file(
                                ".rcub-update-restart.html");
                            Some(system::update_restart_success_text(
                                &saved, &lang))
                        } else {
                            let _ = std::fs::remove_file(
                                ".rcub-update-restart.html");
                            None
                        };
                    let text = if let Some(checklist) = update_checklist {
                        if load_errs.is_empty() {
                            checklist
                        } else {
                            let items = load_errs.iter()
                                .map(|e| format!("{} <code>{}</code>",
                                    tg("5352826511328061481", "✖️"),
                                    esc(e.split(": ").next().unwrap_or(e))))
                                .collect::<Vec<_>>().join("\n");
                            format!("{checklist}\n<blockquote expandable>{items}</blockquote>")
                        }
                    } else if load_errs.is_empty() {
                        if lang == "ru" {
                            format!("{} Твой <b>RCUB</b> полностью загружен!\n<blockquote><b>Kernel:</b><code> {kernel_s} </code>s. <b>Modules:</b><code> {mod_s} </code>s.</blockquote>",
                                tg("5350488794988587368", "🎶"))
                        } else {
                            format!("{} Your <b>RCUB</b> is fully loaded!\n<blockquote><b>Kernel:</b><code> {kernel_s} </code>s. <b>Modules:</b><code> {mod_s} </code>s.</blockquote>",
                                tg("5350488794988587368", "🎶"))
                        }
                    } else {
                        let items = load_errs.iter()
                            .map(|e| format!("{} <code>{}</code>",
                                tg("5352826511328061481", "✖️"),
                                esc(e.split(": ").next().unwrap_or(e))))
                            .collect::<Vec<_>>().join("\n");
                        if lang == "ru" {
                            format!("{} Твой <b>RCUB</b> <b>загружен с ошибками</b> :(\n<blockquote><b>Kernel:</b><code> {kernel_s} </code>s. <b>Modules Error:</b><code> {}</code></blockquote><b>Модули, которые не загрузились:</b>\n<blockquote expandable>{items}</blockquote>",
                                tg("5352826511328061481", "✖️"), load_errs.len())
                        } else {
                            format!("{} Your <b>RCUB</b> <b>loaded with errors</b> :(\n<blockquote><b>Kernel:</b><code> {kernel_s} </code>s. <b>Modules Error:</b><code> {}</code></blockquote><b>Modules that did not load:</b>\n<blockquote expandable>{items}</blockquote>",
                                tg("5352826511328061481", "✖️"), load_errs.len())
                        }
                    };
                    let is_update_restart = parts.get(3) == Some(&"update");
                    match resolve_peer_ref(&client, &session, &json!({"chat_id": chat_id})).await {
                        Ok(peer) => {
                            if let Err(e) = client.edit_message(peer, msg_id,
                                html_input_preview(&text, !is_update_restart)).await {
                                if !e.to_string().contains("MESSAGE_NOT_MODIFIED") {
                                    let _ = client.send_message(peer, html_input(&text)).await;
                                }
                            }
                        }
                        Err(_) => {}
                    }
                }
            }
        }
        if let Some(log_chat) = log_chat {
            let text = log_startup_text(&prefix, &lang, st.py.as_ref().map(|py| py.load_errors().len()).unwrap_or(0));
            if let Ok(peer) = resolve_peer_ref(&client, &session, &json!({"chat_id": log_chat})).await {
                let _ = client.send_message(peer, html_input(&text)).await;
            }
            // log_bot.py update_check_loop: every 60 s, only in a
            // git checkout; notify once per newest SHA.
            let (lc, sess, lang2, prefix2) =
                (client.clone(), Arc::clone(&session), lang.clone(), prefix.clone());
            tokio::spawn(async move {
                let mut last_notified = String::new();
                loop {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    if !std::path::Path::new(".git").exists() {
                        continue;
                    }
                    let out = tokio::process::Command::new("git")
                        .args(["log", "HEAD..@{u}",
                               "--format=%h\x1f%s\x1f%an\x1f%ci"])
                        .output().await;
                    let Ok(out) = out else { continue };
                    if !out.status.success() { continue; }
                    let text = String::from_utf8_lossy(&out.stdout);
                    let commits: Vec<Vec<&str>> = text.lines()
                        .map(|l| l.split('\u{1f}').collect())
                        .filter(|p: &Vec<&str>| p.len() == 4).collect();
                    if commits.is_empty() { continue; }
                    let newest = commits[0][0].to_string();
                    if newest == last_notified { continue; }
                    last_notified = newest;
                    let (_, branch) = git_head_info();
                    let mut msg = format!(
                        "{} <b>{} updates available for branch</b> <code>{branch}</code>\n\n",
                        tg("5465300082628763143", "💬"), commits.len());
                    for c in commits.iter().take(5) {
                        msg += &format!(
                            "<blockquote><code>{}</code> {} | {} | By {}</blockquote>\n",
                            esc(c[0]), esc(c[1]), esc(&c[3][..16.min(c[3].len())]), esc(c[2]));
                    }
                    if commits.len() > 5 {
                        msg += &format!("<blockquote>... and {} more commits</blockquote>\n",
                            commits.len() - 5);
                    }
                    msg += &format!("\n<code>{prefix2}update</code>");
                    let _ = lang2;
                    if let Ok(peer) = resolve_peer_ref(
                        &lc, &sess, &json!({"chat_id": log_chat})).await {
                        let _ = lc.send_message(peer, html_input(&msg)).await;
                    }
                }
            });
        }
    }
    let mut updates = client.stream_updates(updates, UpdatesConfiguration { catch_up: false }).await?;
    let mut attempt: u32 = 0;
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            // SenderPool runner died: the updates channel cannot be
            // rebuilt in-process, exit 42 so run.sh restarts us.
            _ = &mut pool => {
                eprintln!(" [updates] sender pool stopped; restarting");
                inline::kill_bot_api_children();
                std::process::exit(42);
            }
            upd = updates.next() => {
                let upd = match upd {
                    Ok(upd) => { attempt = 0; upd }
                    Err(e) => {
                        attempt += 1;
                        let delay = web::reconnect_delay(attempt);
                        eprintln!(" [updates] stream error: {e}; reconnect in {delay:?} (attempt {attempt})");
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                };
                match upd {
                    Update::NewMessage(msg) => {
                        dispatch_message(client.clone(), msg, Arc::clone(&st), false);
                    }
                    Update::MessageEdited(msg) => {
                        // Module `messageedited` (+raw) handlers in
                        // parallel with the command dispatcher.
                        spawn_py_event_msg(client.clone(), msg.clone().into_inner(),
                                           Arc::clone(&st), "messageedited");
                        dispatch_message(client.clone(), msg, Arc::clone(&st), true);
                    }
                    Update::MessageDeleted(deleted) => {
                        let ids: Vec<i64> =
                            deleted.messages().iter().map(|i| *i as i64).collect();
                        let channel_id = deleted.channel_id();
                        let chat_id = channel_id.map(channel_dialog_id).unwrap_or(0);
                        spawn_py_event_detached(
                            client.clone(), Arc::clone(&st), "messagedeleted",
                            serde_json::json!({
                                "deleted_ids": ids,
                                "chat_id": chat_id,
                                "channel_id": channel_id,
                                "raw": {
                                    "__type__": if channel_id.is_some() {
                                        "UpdateDeleteChannelMessages"
                                    } else {
                                        "UpdateDeleteMessages"
                                    },
                                    "messages": ids,
                                    "channel_id": channel_id,
                                },
                            }),
                            chat_id,
                        );
                    }
                    Update::InlineSend(send) => {
                        // Chosen inline result on the user client
                        // (bot path delivers ChosenInlineResult too).
                        if let Some(py) = &st.py {
                            let query = send.text().to_string();
                            let (temp_id, typed) = split_chosen_query(&query, send.result_id());
                            let inline_id = send.message_id().map(|id| match id {
                                grammers_tl_types::enums::InputBotInlineMessageId::Id(t) =>
                                    format!("{}:{}:{}", t.dc_id, t.id, t.access_hash),
                                grammers_tl_types::enums::InputBotInlineMessageId::Id64(t) =>
                                    format!("{}:{}:{}:{}", t.dc_id, t.owner_id, t.id, t.access_hash),
                            });
                            let outputs = py.chosen(0, send.sender_id().bare_id().unwrap_or(0), 0,
                                serde_json::json!({
                                    "temp_id": temp_id,
                                    "query": query,
                                    "typed_text": typed,
                                    "inline_message_id": inline_id,
                                })).await;
                            render_chosen_outputs(&st, inline_id.as_deref(), outputs).await;
                        }
                    }
                    Update::CallbackQuery(_) => {}
                    Update::InlineQuery(_) => {}
                    Update::GuestChatQuery(_) => {}
                    Update::Raw(raw) => {
                        let raw_json = raw_update_json(&raw.raw);
                        let name = raw_json["__type__"].as_str().unwrap_or("Raw");
                        // Only serialize/deliver when a module listens
                        // (typing/status updates are frequent).
                        let event_type = raw_event_type(&raw.raw);
                        let chat_id =
                            raw_json["chat_id"].as_i64().unwrap_or(0);
                        let sender_id =
                            raw_json["sender_id"].as_i64().unwrap_or(0);
                        spawn_py_event_detached(
                            client.clone(), Arc::clone(&st), event_type,
                            serde_json::json!({
                                "chat_id": chat_id,
                                "sender_id": sender_id,
                                "user_id": raw_json["user_id"].clone(),
                                "max_id": raw_json["max_id"].clone(),
                                "inbox": raw_json["inbox"].clone(),
                                "typing": raw_json["typing"].clone(),
                                "raw_type": name,
                                "raw": raw_json,
                            }),
                            chat_id,
                        );
                    }
                    _ => {}
                }
            }
        }
    }
    println!(" [root]: Bye!");
    let _ = updates.sync_update_state().await;
    if let Some(handle) = web_handle.take() {
        handle.abort();
    }
    web::clear_telegram_client();
    pool_handle.quit();
    let _ = pool.await;
    Ok(())
}
// ---------------------------------------------------------------------------
// Python module client actions (pymodules RPC) executed on the real client,
// plus rendering of module outputs/buttons. Design/texts unchanged: buttons
// render as MCUB rich tg-button rows in the edited/sent message and as a
// Bot-API keyboard on inline-bot forms; tokens route back via callback.
// ---------------------------------------------------------------------------
use grammers_client::peer::Peer;
use grammers_session::types::{PeerId, PeerKind, PeerRef};
use grammers_session::Session as _;
use serde_json::{json, Value as Json};

fn peer_kind_str(id: PeerId) -> &'static str {
    match id.kind() {
        PeerKind::User => "user",
        PeerKind::Chat => "chat",
        PeerKind::Channel => "channel",
    }
}

fn peer_bare(peer: &grammers_tl_types::enums::Peer) -> i64 {
    use grammers_tl_types::enums::Peer as P;
    match peer {
        P::User(u) => u.user_id,
        P::Chat(c) => c.chat_id,
        P::Channel(c) => c.channel_id,
    }
}

fn peer_kind_name(peer: &grammers_tl_types::enums::Peer) -> &'static str {
    use grammers_tl_types::enums::Peer as P;
    match peer {
        P::User(_) => "user",
        P::Chat(_) => "chat",
        P::Channel(_) => "channel",
    }
}

fn entity_json_peer(peer: &Peer) -> Json {
    let id = peer.id();
    let (first_name, last_name, title, bot, verified, premium, megagroup, broadcast) = match peer {
        Peer::User(u) => (
            u.first_name().unwrap_or_default().to_string(),
            u.last_name().unwrap_or_default().to_string(),
            String::new(),
            u.is_bot(),
            u.verified(),
            match &u.raw {
                grammers_tl_types::enums::User::User(t) => t.premium,
                _ => false,
            },
            false,
            false,
        ),
        Peer::Group(g) => (
            String::new(),
            String::new(),
            g.title().unwrap_or_default().to_string(),
            false,
            false,
            false,
            g.is_megagroup(),
            false,
        ),
        Peer::Channel(c) => {
            use grammers_session::types::ChannelKind;
            (
                String::new(),
                String::new(),
                c.title().to_string(),
                false,
                false,
                false,
                matches!(c.kind(), Some(ChannelKind::Megagroup) | Some(ChannelKind::Gigagroup)),
                matches!(c.kind(), Some(ChannelKind::Broadcast)),
            )
        }
        Peer::Community(c) => (
            String::new(),
            String::new(),
            c.title().to_string(),
            false,
            false,
            false,
            false,
            false,
        ),
    };
    let access_hash = match peer {
        Peer::User(u) => match &u.raw {
            grammers_tl_types::enums::User::User(t) => {
                t.access_hash.unwrap_or(0)
            }
            _ => 0,
        },
        Peer::Channel(c) => c.raw.access_hash.unwrap_or(0),
        _ => 0,
    };
    json!({
        "access_hash": access_hash,
        "id": id.bare_id().unwrap_or(0),
        "chat_id": id.bot_api_dialog_id().unwrap_or(0),
        "kind": peer_kind_str(id),
        "username": peer.username(),
        "first_name": first_name,
        "last_name": last_name,
        "title": title,
        "bot": bot,
        "verified": verified,
        "premium": premium,
        "megagroup": megagroup,
        "broadcast": broadcast,
    })
}

fn b64_encode(bytes: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(T[(b[0] >> 2) as usize] as char);
        out.push(T[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { T[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(b[2] & 63) as usize] as char } else { '=' });
    }
    out
}

/// TL MessageEntity -> sidecar dict (UTF-16 offset/length, type names
/// the Python _Entity wrapper expects).
fn entity_json(e: &grammers_tl_types::enums::MessageEntity) -> Json {
    use grammers_tl_types::enums::MessageEntity as E;
    let (kind, offset, length, extra) = match e {
        E::Unknown(t) => ("unknown", t.offset, t.length, json!({})),
        E::Mention(t) => ("mention", t.offset, t.length, json!({})),
        E::Hashtag(t) => ("hashtag", t.offset, t.length, json!({})),
        E::BotCommand(t) => ("bot_command", t.offset, t.length, json!({})),
        E::Url(t) => ("url", t.offset, t.length, json!({})),
        E::Email(t) => ("email", t.offset, t.length, json!({})),
        E::Bold(t) => ("bold", t.offset, t.length, json!({})),
        E::Italic(t) => ("italic", t.offset, t.length, json!({})),
        E::Code(t) => ("code", t.offset, t.length, json!({})),
        E::Pre(t) => ("pre", t.offset, t.length, json!({"language": t.language})),
        E::TextUrl(t) => ("text_url", t.offset, t.length, json!({"url": t.url})),
        E::MentionName(t) => ("mention_name", t.offset, t.length, json!({"user_id": t.user_id})),
        E::InputMessageEntityMentionName(t) => ("mention_name", t.offset, t.length, json!({})),
        E::Phone(t) => ("phone", t.offset, t.length, json!({})),
        E::Cashtag(t) => ("cashtag", t.offset, t.length, json!({})),
        E::Underline(t) => ("underline", t.offset, t.length, json!({})),
        E::Strike(t) => ("strike", t.offset, t.length, json!({})),
        E::Blockquote(t) => ("blockquote", t.offset, t.length, json!({"collapsed": t.collapsed})),
        E::BankCard(t) => ("bank_card", t.offset, t.length, json!({})),
        E::Spoiler(t) => ("spoiler", t.offset, t.length, json!({})),
        E::CustomEmoji(t) => ("custom_emoji", t.offset, t.length, json!({"document_id": t.document_id})),
        E::FormattedDate(t) => ("formatted_date", t.offset, t.length, json!({"date": t.date})),
        E::DiffInsert(t) => ("diff_insert", t.offset, t.length, json!({})),
        E::DiffReplace(t) => ("diff_replace", t.offset, t.length, json!({})),
        E::DiffDelete(t) => ("diff_delete", t.offset, t.length, json!({})),
        E::TonAddress(t) => ("ton_address", t.offset, t.length, json!({})),
    };
    let mut out = json!({"type": kind, "offset": offset, "length": length});
    if let (Some(dst), Some(src)) = (out.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    out
}

/// Sidecar entity dicts -> TL entities. Unknown types are dropped,
/// never guessed.
fn entities_from_json(arr: &Json) -> Vec<grammers_tl_types::enums::MessageEntity> {
    use grammers_tl_types::{enums::MessageEntity as E, types as t};
    let mut out = Vec::new();
    let Some(items) = arr.as_array() else { return out };
    for item in items {
        let offset = item.get("offset").and_then(Json::as_i64).unwrap_or(0) as i32;
        let length = item.get("length").and_then(Json::as_i64).unwrap_or(0) as i32;
        if length <= 0 {
            continue;
        }
        let e = match item.get("type").and_then(Json::as_str).unwrap_or("") {
            "mention" => E::Mention(t::MessageEntityMention { offset, length }),
            "hashtag" => E::Hashtag(t::MessageEntityHashtag { offset, length }),
            "bot_command" => E::BotCommand(t::MessageEntityBotCommand { offset, length }),
            "url" => E::Url(t::MessageEntityUrl { offset, length }),
            "email" => E::Email(t::MessageEntityEmail { offset, length }),
            "bold" => E::Bold(t::MessageEntityBold { offset, length }),
            "italic" => E::Italic(t::MessageEntityItalic { offset, length }),
            "code" => E::Code(t::MessageEntityCode { offset, length }),
            "pre" => E::Pre(t::MessageEntityPre {
                offset,
                length,
                language: item.get("language").and_then(Json::as_str).unwrap_or_default().into(),
            }),
            "text_url" => E::TextUrl(t::MessageEntityTextUrl {
                offset,
                length,
                url: item.get("url").and_then(Json::as_str).unwrap_or_default().into(),
            }),
            "mention_name" => E::MentionName(t::MessageEntityMentionName {
                offset,
                length,
                user_id: item.get("user_id").and_then(Json::as_i64).unwrap_or(0),
            }),
            "phone" => E::Phone(t::MessageEntityPhone { offset, length }),
            "cashtag" => E::Cashtag(t::MessageEntityCashtag { offset, length }),
            "underline" => E::Underline(t::MessageEntityUnderline { offset, length }),
            "strike" => E::Strike(t::MessageEntityStrike { offset, length }),
            "blockquote" => E::Blockquote(t::MessageEntityBlockquote {
                collapsed: item.get("collapsed").and_then(Json::as_bool).unwrap_or(false),
                offset,
                length,
            }),
            "bank_card" => E::BankCard(t::MessageEntityBankCard { offset, length }),
            "spoiler" => E::Spoiler(t::MessageEntitySpoiler { offset, length }),
            "custom_emoji" => E::CustomEmoji(t::MessageEntityCustomEmoji {
                offset,
                length,
                document_id: item.get("document_id").and_then(Json::as_i64).unwrap_or(0),
            }),
            _ => continue,
        };
        out.push(e);
    }
    out
}

fn photo_size_json(size: &grammers_tl_types::enums::PhotoSize) -> Json {
    use grammers_tl_types::enums::PhotoSize as P;
    match size {
        P::Empty(t) => json!({"type": t.r#type, "w": 0, "h": 0, "size": 0}),
        P::Size(t) => json!({"type": t.r#type, "w": t.w, "h": t.h, "size": t.size}),
        P::PhotoCachedSize(t) => json!({"type": t.r#type, "w": t.w, "h": t.h, "size": t.bytes.len()}),
        P::PhotoStrippedSize(t) => json!({"type": t.r#type, "w": 0, "h": 0, "size": t.bytes.len()}),
        P::Progressive(t) => json!({"type": t.r#type, "w": t.w, "h": t.h,
            "size": t.sizes.iter().max().copied().unwrap_or(0)}),
        P::PhotoPathSize(t) => json!({"type": t.r#type, "w": 0, "h": 0, "size": t.bytes.len()}),
    }
}

fn attributes_json(attrs: &[grammers_tl_types::enums::DocumentAttribute]) -> Json {
    use grammers_tl_types::enums::DocumentAttribute as A;
    Json::Array(attrs.iter().map(|a| match a {
        A::ImageSize(t) => json!({"type": "imagesize", "w": t.w, "h": t.h}),
        A::Animated => json!({"type": "animated"}),
        A::Sticker(t) => json!({"type": "sticker", "alt": t.alt, "mask": t.mask}),
        A::Video(t) => json!({"type": "video", "duration": t.duration, "w": t.w, "h": t.h,
            "round_message": t.round_message, "supports_streaming": t.supports_streaming,
            "nosound": t.nosound}),
        A::Audio(t) => json!({"type": "audio", "duration": t.duration, "title": t.title,
            "performer": t.performer, "voice": t.voice}),
        A::Filename(t) => json!({"type": "filename", "file_name": t.file_name}),
        A::HasStickers => json!({"type": "hasstickers"}),
        A::CustomEmoji(t) => json!({"type": "custom_emoji", "alt": t.alt}),
    }).collect())
}

/// Document kind the way Telethon slots see it: sticker/voice/audio/
/// gif/video/document.
fn document_kind(raw: &grammers_tl_types::types::MessageMediaDocument) -> &'static str {
    use grammers_tl_types::enums::DocumentAttribute as A;
    if raw.voice {
        return "voice";
    }
    let Some(grammers_tl_types::enums::Document::Document(doc)) = &raw.document else {
        return "document";
    };
    let mut kind = "document";
    for attr in &doc.attributes {
        match attr {
            A::Sticker(_) => return "sticker",
            A::Audio(a) => kind = if a.voice { "voice" } else { "audio" },
            A::Video(_) => kind = "video",
            A::Animated => kind = "gif",
            _ => {}
        }
    }
    if kind == "document" && doc.mime_type.starts_with("video/") {
        kind = "video";
    }
    if kind == "document" && doc.mime_type.starts_with("audio/") {
        kind = "audio";
    }
    kind
}

fn document_json(raw: &grammers_tl_types::types::MessageMediaDocument, kind: &str) -> Json {
    use grammers_tl_types::enums::DocumentAttribute as A;
    let mut out = json!({
        "kind": kind,
        "spoiler": raw.spoiler,
        "ttl": raw.ttl_seconds,
        "voice": raw.voice,
        "round": raw.round,
        "video_note": raw.round,
    });
    if let Some(grammers_tl_types::enums::Document::Document(doc)) = &raw.document {
        let (mut name, mut duration, mut w, mut h, mut title, mut performer, mut alt) =
            (None, None, None, None, None, None, None);
        let mut animated = false;
        for attr in &doc.attributes {
            match attr {
                A::Filename(t) => name = Some(t.file_name.clone()),
                A::Video(t) => { duration = Some(t.duration); w = Some(t.w); h = Some(t.h); }
                A::Audio(t) => {
                    duration = Some(t.duration as f64);
                    title = t.title.clone();
                    performer = t.performer.clone();
                }
                A::ImageSize(t) => { w = Some(t.w); h = Some(t.h); }
                A::Sticker(t) => alt = Some(t.alt.clone()),
                A::Animated => animated = true,
                _ => {}
            }
        }
        let thumbs: Vec<Json> = doc.thumbs.as_deref().unwrap_or(&[]).iter().map(photo_size_json).collect();
        if let Some(obj) = out.as_object_mut() {
            obj.insert("id".into(), json!(doc.id));
            obj.insert("access_hash".into(), json!(doc.access_hash));
            obj.insert("file_reference".into(), json!(b64_encode(&doc.file_reference)));
            obj.insert("dc_id".into(), json!(doc.dc_id));
            obj.insert("date".into(), json!(doc.date));
            obj.insert("mime_type".into(), json!(doc.mime_type));
            obj.insert("size".into(), json!(doc.size));
            obj.insert("name".into(), json!(name));
            obj.insert("file_name".into(), json!(name));
            obj.insert("duration".into(), json!(duration));
            obj.insert("width".into(), json!(w));
            obj.insert("height".into(), json!(h));
            obj.insert("w".into(), json!(w));
            obj.insert("h".into(), json!(h));
            obj.insert("title".into(), json!(title));
            obj.insert("performer".into(), json!(performer));
            obj.insert("alt".into(), json!(alt));
            obj.insert("animated".into(), json!(animated || kind == "gif"));
            obj.insert("gif".into(), json!(kind == "gif"));
            obj.insert("attributes".into(), attributes_json(&doc.attributes));
            obj.insert("thumbs".into(), Json::Array(thumbs));
        }
    }
    out
}

fn photo_json(raw: &grammers_tl_types::types::MessageMediaPhoto) -> Json {
    let mut out = json!({
        "kind": "photo",
        "spoiler": raw.spoiler,
        "ttl": raw.ttl_seconds,
    });
    if let Some(grammers_tl_types::enums::Photo::Photo(photo)) = &raw.photo {
        let sizes: Vec<Json> = photo.sizes.iter().map(photo_size_json).collect();
        let biggest = sizes.iter().max_by_key(|s| s.get("size").and_then(Json::as_i64).unwrap_or(0));
        if let Some(obj) = out.as_object_mut() {
            obj.insert("id".into(), json!(photo.id));
            obj.insert("access_hash".into(), json!(photo.access_hash));
            obj.insert("file_reference".into(), json!(b64_encode(&photo.file_reference)));
            obj.insert("dc_id".into(), json!(photo.dc_id));
            obj.insert("date".into(), json!(photo.date));
            obj.insert("has_stickers".into(), json!(photo.has_stickers));
            obj.insert("width".into(), biggest.and_then(|s| s.get("w").cloned()).unwrap_or(Json::Null));
            obj.insert("height".into(), biggest.and_then(|s| s.get("h").cloned()).unwrap_or(Json::Null));
            obj.insert("size".into(), biggest.and_then(|s| s.get("size").cloned()).unwrap_or(Json::Null));
            obj.insert("sizes".into(), Json::Array(sizes.clone()));
            obj.insert("video_sizes".into(), match &photo.video_sizes {
                Some(list) => Json::Array(list.iter().map(|v| match v {
                    grammers_tl_types::enums::VideoSize::Size(t) => json!({
                        "type": t.r#type, "w": t.w, "h": t.h,
                        "size": t.size,
                        "video_start_ts": t.video_start_ts,
                    }),
                    grammers_tl_types::enums::VideoSize::EmojiMarkup(t) =>
                        json!({"type": "emoji_markup",
                               "emoji_id": t.emoji_id}),
                    grammers_tl_types::enums::VideoSize::StickerMarkup(_) =>
                        json!({"type": "sticker_markup"}),
                }).collect()),
                None => Json::Null,
            });
            obj.insert("thumbs".into(), Json::Array(sizes));
        }
    }
    out
}


fn raw_chat_json(chat: &grammers_tl_types::enums::Chat) -> Json {
    use grammers_tl_types::enums::Chat as C;
    match chat {
        C::Channel(t) => json!({"__type__": "Channel", "id": t.id,
            "title": t.title, "username": t.username,
            "broadcast": t.broadcast, "megagroup": t.megagroup,
            "access_hash": t.access_hash}),
        C::Chat(t) => json!({"__type__": "Chat", "id": t.id,
            "title": t.title}),
        C::Empty(t) => json!({"__type__": "ChatEmpty", "id": t.id}),
        C::Forbidden(t) => json!({"__type__": "ChatForbidden",
            "id": t.id, "title": t.title}),
        C::ChannelForbidden(t) => json!({
            "__type__": "ChannelForbidden", "id": t.id,
            "title": t.title, "access_hash": t.access_hash}),
        _ => json!({"__type__": "Chat"}),
    }
}

fn raw_photo_json(photo: &grammers_tl_types::enums::Photo) -> Json {
    match photo {
        grammers_tl_types::enums::Photo::Photo(_) => {
            let wrapper = grammers_tl_types::types::MessageMediaPhoto {
                spoiler: false,
                live_photo: false,
                photo: Some(photo.clone()),
                video: None,
                ttl_seconds: None,
            };
            photo_json(&wrapper)
        }
        grammers_tl_types::enums::Photo::Empty(t) => json!({
            "kind": "photo", "id": t.id, "sizes": [],
        }),
    }
}

fn raw_document_enum_json(
    doc: &grammers_tl_types::enums::Document,
) -> Json {
    match doc {
        grammers_tl_types::enums::Document::Document(_) => {
            let wrapper =
                grammers_tl_types::types::MessageMediaDocument {
                    nopremium: false,
                    spoiler: false,
                    video: false,
                    round: false,
                    voice: false,
                    document: Some(doc.clone()),
                    alt_documents: None,
                    video_cover: None,
                    video_timestamp: None,
                    ttl_seconds: None,
                };
            document_json(&wrapper, document_kind(&wrapper))
        }
        grammers_tl_types::enums::Document::Empty(t) => json!({
            "kind": "document", "id": t.id,
        }),
    }
}

fn story_item_json(item: &grammers_tl_types::enums::StoryItem) -> Json {
    use grammers_tl_types::enums::StoryItem as S;
    match item {
        S::Item(t) => json!({
            "__type__": "StoryItem",
            "id": t.id,
            "date": t.date,
            "expire_date": t.expire_date,
            "caption": t.caption,
            "pinned": t.pinned,
            "public": t.public,
            "close_friends": t.close_friends,
            "noforwards": t.noforwards,
            "edited": t.edited,
            "out": t.out,
            "media": raw_media_json(&t.media),
            "music": t.music.as_ref().map(raw_document_enum_json),
            "from_id": t.from_id.as_ref().map(peer_json),
        }),
        S::Skipped(t) => json!({
            "__type__": "StoryItemSkipped",
            "id": t.id,
            "date": t.date,
            "expire_date": t.expire_date,
            "close_friends": t.close_friends,
        }),
        S::Deleted(t) => json!({
            "__type__": "StoryItemDeleted",
            "id": t.id,
        }),
    }
}

fn webpage_json(page: &grammers_tl_types::enums::WebPage) -> Json {
    use grammers_tl_types::enums::WebPage as W;
    match page {
        W::Page(t) => json!({
            "kind": "webpage",
            "id": t.id,
            "url": t.url,
            "display_url": t.display_url,
            "hash": t.hash,
            "type": t.r#type,
            "site_name": t.site_name,
            "title": t.title,
            "description": t.description,
            "photo": t.photo.as_ref().map(raw_photo_json),
            "document": t.document.as_ref()
                .map(raw_document_enum_json),
            "author": t.author,
            "duration": t.duration,
            "embed_url": t.embed_url,
            "embed_type": t.embed_type,
            "embed_width": t.embed_width,
            "embed_height": t.embed_height,
            "has_large_media": t.has_large_media,
            "attributes": t.attributes.as_ref().map(|attrs| {
                attrs.iter().map(|a| match a {
                    grammers_tl_types::enums::WebPageAttribute::Story(st) =>
                        json!({
                            "__type__": "WebPageAttributeStory",
                            "peer": peer_json(&st.peer),
                            "id": st.id,
                            "story": st.story.as_ref()
                                .map(story_item_json),
                        }),
                    grammers_tl_types::enums::WebPageAttribute::Theme(th) =>
                        json!({"__type__": "WebPageAttributeTheme",
                               "documents": th.documents.as_deref()
                                   .unwrap_or(&[]).iter()
                                   .map(raw_document_enum_json)
                                   .collect::<Vec<_>>()}),
                    grammers_tl_types::enums::WebPageAttribute::StickerSet(ss) =>
                        json!({"__type__": "WebPageAttributeStickerSet",
                               "stickers": ss.stickers.iter()
                                   .map(raw_document_enum_json)
                                   .collect::<Vec<_>>()}),
                    grammers_tl_types::enums::WebPageAttribute::UniqueStarGift(g) =>
                        json!({"__type__": "WebPageAttributeUniqueStarGift",
                               "gift": star_gift_json(&g.gift)}),
                    _ => json!({"__type__": "WebPageAttribute"}),
                }).collect::<Vec<_>>()
            }),
        }),
        W::Empty(t) => json!({"kind": "webpage", "id": t.id}),
        W::Pending(t) => json!({
            "kind": "webpage", "id": t.id, "url": t.url,
            "date": t.date,
        }),
        W::NotModified(_) => json!({"kind": "webpage"}),
    }
}


fn star_gift_rarity_json(
    rarity: &grammers_tl_types::enums::StarGiftAttributeRarity,
) -> Json {
    use grammers_tl_types::enums::StarGiftAttributeRarity as R;
    match rarity {
        R::Rarity(t) => json!({
            "__type__": "StarGiftAttributeRarity",
            "permille": t.permille,
        }),
        R::Uncommon => json!({"__type__": "StarGiftAttributeRarityUncommon"}),
        R::Rare => json!({"__type__": "StarGiftAttributeRarityRare"}),
        R::Epic => json!({"__type__": "StarGiftAttributeRarityEpic"}),
        R::Legendary => json!({"__type__": "StarGiftAttributeRarityLegendary"}),
    }
}

fn text_with_entities_json(
    value: &grammers_tl_types::enums::TextWithEntities,
) -> Json {
    let grammers_tl_types::enums::TextWithEntities::Entities(t) = value;
    json!({
        "__type__": "TextWithEntities",
        "text": t.text,
        "entities": t.entities.iter().map(entity_json)
            .collect::<Vec<_>>(),
    })
}

fn star_gift_attribute_json(
    attr: &grammers_tl_types::enums::StarGiftAttribute,
) -> Json {
    use grammers_tl_types::enums::StarGiftAttribute as A;
    match attr {
        A::Model(t) => json!({
            "__type__": "StarGiftAttributeModel",
            "name": t.name,
            "document": raw_document_enum_json(&t.document),
            "rarity": star_gift_rarity_json(&t.rarity),
            "crafted": t.crafted,
        }),
        A::Pattern(t) => json!({
            "__type__": "StarGiftAttributePattern",
            "name": t.name,
            "document": raw_document_enum_json(&t.document),
            "rarity": star_gift_rarity_json(&t.rarity),
        }),
        A::Backdrop(t) => json!({
            "__type__": "StarGiftAttributeBackdrop",
            "name": t.name,
            "backdrop_id": t.backdrop_id,
            "center_color": t.center_color,
            "edge_color": t.edge_color,
            "pattern_color": t.pattern_color,
            "text_color": t.text_color,
            "rarity": star_gift_rarity_json(&t.rarity),
        }),
        A::OriginalDetails(t) => json!({
            "__type__": "StarGiftAttributeOriginalDetails",
            "sender_id": t.sender_id.as_ref().map(peer_json),
            "recipient_id": peer_json(&t.recipient_id),
            "date": t.date,
            "message": t.message.as_ref().map(text_with_entities_json),
        }),
    }
}

fn star_gift_json(gift: &grammers_tl_types::enums::StarGift) -> Json {
    use grammers_tl_types::enums::StarGift as G;
    match gift {
        G::Gift(t) => json!({
            "__type__": "StarGift",
            "id": t.id,
            "sticker": raw_document_enum_json(&t.sticker),
            "stars": t.stars,
            "title": t.title,
            "availability_remains": t.availability_remains,
            "availability_total": t.availability_total,
            "convert_stars": t.convert_stars,
            "upgrade_stars": t.upgrade_stars,
            "limited": t.limited,
            "sold_out": t.sold_out,
            "birthday": t.birthday,
            "require_premium": t.require_premium,
            "first_sale_date": t.first_sale_date,
            "last_sale_date": t.last_sale_date,
        }),
        G::Unique(t) => json!({
            "__type__": "StarGiftUnique",
            "id": t.id,
            "gift_id": t.gift_id,
            "title": t.title,
            "slug": t.slug,
            "num": t.num,
            "owner_id": t.owner_id.as_ref().map(peer_json),
            "owner_name": t.owner_name,
            "owner_address": t.owner_address,
            "attributes": t.attributes.iter()
                .map(star_gift_attribute_json).collect::<Vec<_>>(),
            "availability_issued": t.availability_issued,
            "availability_total": t.availability_total,
            "value_amount": t.value_amount,
            "value_currency": t.value_currency,
            "value_usd_amount": t.value_usd_amount,
            "theme_peer": t.theme_peer.as_ref().map(peer_json),
            "burned": t.burned,
            "crafted": t.crafted,
        }),
    }
}

fn saved_gift_json(
    gift: &grammers_tl_types::enums::SavedStarGift,
) -> Json {
    let grammers_tl_types::enums::SavedStarGift::Gift(t) = gift;
    json!({
        "__type__": "SavedStarGift",
        "name_hidden": t.name_hidden,
        "unsaved": t.unsaved,
        "refunded": t.refunded,
        "can_upgrade": t.can_upgrade,
        "pinned_to_top": t.pinned_to_top,
        "from_id": t.from_id.as_ref().map(peer_json),
        "date": t.date,
        "gift": star_gift_json(&t.gift),
        "message": t.message.as_ref().map(text_with_entities_json),
        "msg_id": t.msg_id,
        "saved_id": t.saved_id,
        "convert_stars": t.convert_stars,
        "upgrade_stars": t.upgrade_stars,
        "transfer_stars": t.transfer_stars,
        "gift_num": t.gift_num,
    })
}

/// RichMessage as Telethon sees it: blocks with photo/document refs
/// plus the photos/documents vectors.
fn rich_message_json(
    rich: &grammers_tl_types::enums::RichMessage,
) -> Json {
    let grammers_tl_types::enums::RichMessage::Message(t) = rich;
    json!({
        "__type__": "RichMessage",
        "rtl": t.rtl,
        "part": t.part,
        "blocks": t.blocks.iter().map(page_block_json)
            .collect::<Vec<_>>(),
        "photos": t.photos.iter().map(raw_photo_json)
            .collect::<Vec<_>>(),
        "documents": t.documents.iter()
            .map(raw_document_enum_json).collect::<Vec<_>>(),
    })
}

fn page_block_json(block: &grammers_tl_types::enums::PageBlock) -> Json {
    use grammers_tl_types::enums::PageBlock as B;
    match block {
        B::Photo(t) => json!({
            "__type__": "PageBlockPhoto", "photo_id": t.photo_id,
            "caption": page_caption_json(&t.caption),
            "url": t.url, "webpage_id": t.webpage_id,
        }),
        B::Video(t) => json!({
            "__type__": "PageBlockVideo", "video_id": t.video_id,
            "caption": page_caption_json(&t.caption),
            "autoplay": t.autoplay, "loop": t.r#loop,
        }),
        B::Audio(t) => json!({
            "__type__": "PageBlockAudio", "audio_id": t.audio_id,
            "caption": page_caption_json(&t.caption),
        }),
        B::Cover(t) => json!({
            "__type__": "PageBlockCover",
            "cover": page_block_json(&t.cover),
        }),
        B::Slideshow(t) => json!({
            "__type__": "PageBlockSlideshow",
            "items": t.items.iter().map(page_block_json)
                .collect::<Vec<_>>(),
            "caption": page_caption_json(&t.caption),
        }),
        B::Collage(t) => json!({
            "__type__": "PageBlockCollage",
            "items": t.items.iter().map(page_block_json)
                .collect::<Vec<_>>(),
            "caption": page_caption_json(&t.caption),
        }),
        B::Channel(t) => json!({
            "__type__": "PageBlockChannel",
            "channel": raw_chat_json(&t.channel),
        }),
        B::Embed(t) => json!({
            "__type__": "PageBlockEmbed", "url": t.url,
            "html": t.html, "poster_photo_id": t.poster_photo_id,
            "caption": page_caption_json(&t.caption),
        }),
        B::EmbedPost(t) => json!({
            "__type__": "PageBlockEmbedPost", "url": t.url,
            "webpage_id": t.webpage_id,
            "author_photo_id": t.author_photo_id,
            "author": t.author, "date": t.date,
            "blocks": t.blocks.iter().map(page_block_json)
                .collect::<Vec<_>>(),
            "caption": page_caption_json(&t.caption),
        }),
        B::Title(t) => json!({"__type__": "PageBlockTitle",
            "text": rich_text_json(&t.text)}),
        B::Subtitle(t) => json!({"__type__": "PageBlockSubtitle",
            "text": rich_text_json(&t.text)}),
        B::AuthorDate(t) => json!({"__type__": "PageBlockAuthorDate",
            "author": rich_text_json(&t.author), "published_date": t.published_date, "date": t.published_date}),
        B::Header(t) => json!({"__type__": "PageBlockHeader",
            "text": rich_text_json(&t.text)}),
        B::Subheader(t) => json!({"__type__": "PageBlockSubheader",
            "text": rich_text_json(&t.text)}),
        B::Paragraph(t) => json!({"__type__": "PageBlockParagraph",
            "text": rich_text_json(&t.text)}),
        B::Preformatted(t) => json!({
            "__type__": "PageBlockPreformatted",
            "text": rich_text_json(&t.text), "language": t.language}),
        B::Footer(t) => json!({"__type__": "PageBlockFooter",
            "text": rich_text_json(&t.text)}),
        B::Divider => json!({"__type__": "PageBlockDivider"}),
        B::Anchor(t) => json!({"__type__": "PageBlockAnchor",
            "name": t.name}),
        B::List(t) => json!({"__type__": "PageBlockList",
            "items": t.items.iter().map(|item| match item {
                grammers_tl_types::enums::PageListItem::Text(x) => json!({
                    "__type__": "PageListItemText",
                    "text": rich_text_json(&x.text)}),
                grammers_tl_types::enums::PageListItem::Blocks(x) => json!({
                    "__type__": "PageListItemBlocks",
                    "blocks": x.blocks.iter().map(page_block_json)
                        .collect::<Vec<_>>()}),
            }).collect::<Vec<_>>()}),
        B::Blockquote(t) => json!({
            "__type__": "PageBlockBlockquote",
            "text": rich_text_json(&t.text),
            "caption": rich_text_json(&t.caption)}),
        B::Pullquote(t) => json!({
            "__type__": "PageBlockPullquote",
            "text": rich_text_json(&t.text),
            "caption": rich_text_json(&t.caption)}),
        B::Table(t) => json!({"__type__": "PageBlockTable",
            "title": rich_text_json(&t.title)}),
        B::Details(t) => json!({"__type__": "PageBlockDetails",
            "blocks": t.blocks.iter().map(page_block_json)
                .collect::<Vec<_>>(),
            "title": rich_text_json(&t.title), "open": t.open}),
        B::RelatedArticles(t) => json!({
            "__type__": "PageBlockRelatedArticles",
            "title": rich_text_json(&t.title)}),
        B::Map(t) => json!({"__type__": "PageBlockMap",
            "zoom": t.zoom, "w": t.w, "h": t.h,
            "caption": page_caption_json(&t.caption)}),
        B::BlockquoteBlocks(t) => json!({
            "__type__": "PageBlockBlockquoteBlocks",
            "blocks": t.blocks.iter().map(page_block_json)
                .collect::<Vec<_>>(),
            "caption": rich_text_json(&t.caption)}),
        B::Heading1(t) => json!({"__type__": "PageBlockHeading1",
            "text": rich_text_json(&t.text)}),
        B::Heading2(t) => json!({"__type__": "PageBlockHeading2",
            "text": rich_text_json(&t.text)}),
        B::Heading3(t) => json!({"__type__": "PageBlockHeading3",
            "text": rich_text_json(&t.text)}),
        B::Heading4(t) => json!({"__type__": "PageBlockHeading4",
            "text": rich_text_json(&t.text)}),
        B::Heading5(t) => json!({"__type__": "PageBlockHeading5",
            "text": rich_text_json(&t.text)}),
        B::Heading6(t) => json!({"__type__": "PageBlockHeading6",
            "text": rich_text_json(&t.text)}),
        B::Math(t) => json!({"__type__": "PageBlockMath",
            "source": t.source}),
        B::Thinking(t) => json!({"__type__": "PageBlockThinking",
            "text": rich_text_json(&t.text)}),
        B::Unsupported => json!({"__type__": "PageBlockUnsupported"}),
        B::Kicker(t) => json!({"__type__": "PageBlockKicker",
            "text": rich_text_json(&t.text)}),
        B::OrderedList(t) => json!({
            "__type__": "PageBlockOrderedList",
            "reversed": t.reversed, "start": t.start,
            "type": t.r#type,
            "items": t.items.iter().map(|item| match item {
                grammers_tl_types::enums::PageListOrderedItem::Text(x) => json!({
                    "__type__": "PageListOrderedItemText",
                    "num": x.num,
                    "text": rich_text_json(&x.text)}),
                grammers_tl_types::enums::PageListOrderedItem::Blocks(x) => json!({
                    "__type__": "PageListOrderedItemBlocks",
                    "num": x.num,
                    "blocks": x.blocks.iter().map(page_block_json)
                        .collect::<Vec<_>>()}),
            }).collect::<Vec<_>>()}),
        B::InputPageBlockMap(t) => json!({
            "__type__": "InputPageBlockMap",
            "zoom": t.zoom, "w": t.w, "h": t.h,
            "caption": page_caption_json(&t.caption)}),
        B::ButtonRow(t) => json!({
            "__type__": "PageBlockButtonRow",
            "align_left": t.align_left,
            "align_center": t.align_center,
            "align_right": t.align_right,
            "buttons": t.buttons.len()}),
        B::Document(t) => json!({
            "__type__": "PageBlockDocument",
            "document_id": t.document_id,
            "caption": page_caption_json(&t.caption)}),
    }
}

fn page_caption_json(
    caption: &grammers_tl_types::enums::PageCaption,
) -> Json {
    let grammers_tl_types::enums::PageCaption::Caption(t) = caption;
    json!({"__type__": "PageCaption",
           "text": rich_text_json(&t.text),
           "credit": rich_text_json(&t.credit)})
}

fn rich_text_json(text: &grammers_tl_types::enums::RichText) -> Json {
    use grammers_tl_types::enums::RichText as R;
    match text {
        R::TextEmpty => json!({"__type__": "TextEmpty"}),
        R::TextPlain(t) => json!({"__type__": "TextPlain",
            "text": t.text}),
        R::TextBold(t) => json!({"__type__": "TextBold",
            "text": rich_text_json(&t.text)}),
        R::TextItalic(t) => json!({"__type__": "TextItalic",
            "text": rich_text_json(&t.text)}),
        R::TextUnderline(t) => json!({"__type__": "TextUnderline",
            "text": rich_text_json(&t.text)}),
        R::TextStrike(t) => json!({"__type__": "TextStrike",
            "text": rich_text_json(&t.text)}),
        R::TextFixed(t) => json!({"__type__": "TextFixed",
            "text": rich_text_json(&t.text)}),
        R::TextUrl(t) => json!({"__type__": "TextUrl",
            "text": rich_text_json(&t.text), "url": t.url,
            "webpage_id": t.webpage_id}),
        R::TextEmail(t) => json!({"__type__": "TextEmail",
            "text": rich_text_json(&t.text), "email": t.email}),
        R::TextConcat(t) => json!({"__type__": "TextConcat",
            "texts": t.texts.iter().map(rich_text_json)
                .collect::<Vec<_>>()}),
        R::TextSubscript(t) => json!({"__type__": "TextSubscript",
            "text": rich_text_json(&t.text)}),
        R::TextSuperscript(t) => json!({"__type__": "TextSuperscript",
            "text": rich_text_json(&t.text)}),
        R::TextMarked(t) => json!({"__type__": "TextMarked",
            "text": rich_text_json(&t.text)}),
        R::TextPhone(t) => json!({"__type__": "TextPhone",
            "text": rich_text_json(&t.text), "phone": t.phone}),
        R::TextImage(t) => json!({"__type__": "TextImage",
            "document_id": t.document_id, "w": t.w, "h": t.h}),
        R::TextAnchor(t) => json!({"__type__": "TextAnchor",
            "text": rich_text_json(&t.text), "name": t.name}),
        R::TextMath(t) => json!({"__type__": "TextMath",
            "source": t.source}),
        R::TextCustomEmoji(t) => json!({"__type__": "TextCustomEmoji",
            "document_id": t.document_id, "alt": t.alt}),
        R::TextSpoiler(t) => json!({"__type__": "TextSpoiler",
            "text": rich_text_json(&t.text)}),
        R::TextMention(t) => json!({"__type__": "TextMention",
            "text": rich_text_json(&t.text)}),
        R::TextHashtag(t) => json!({"__type__": "TextHashtag",
            "text": rich_text_json(&t.text)}),
        R::TextBotCommand(t) => json!({"__type__": "TextBotCommand",
            "text": rich_text_json(&t.text)}),
        R::TextCashtag(t) => json!({"__type__": "TextCashtag",
            "text": rich_text_json(&t.text)}),
        R::TextAutoUrl(t) => json!({"__type__": "TextAutoUrl",
            "text": rich_text_json(&t.text)}),
        R::TextAutoEmail(t) => json!({"__type__": "TextAutoEmail",
            "text": rich_text_json(&t.text)}),
        R::TextAutoPhone(t) => json!({"__type__": "TextAutoPhone",
            "text": rich_text_json(&t.text)}),
        R::TextBankCard(t) => json!({"__type__": "TextBankCard",
            "text": rich_text_json(&t.text)}),
        R::TextMentionName(t) => json!({"__type__": "TextMentionName",
            "text": rich_text_json(&t.text), "user_id": t.user_id}),
        R::TextDate(t) => json!({"__type__": "TextDate",
            "text": rich_text_json(&t.text), "date": t.date,
            "relative": t.relative, "short_time": t.short_time,
            "long_time": t.long_time, "short_date": t.short_date,
            "long_date": t.long_date, "day_of_week": t.day_of_week}),
        R::TextDiff(t) => json!({"__type__": "TextDiff",
            "text": rich_text_json(&t.text),
            "old_text": rich_text_json(&t.old_text)}),
        R::TextButton(t) => json!({"__type__": "TextButton",
            "text": rich_text_json(&t.text)}),
        R::TextTonAddress(t) => json!({"__type__": "TextTonAddress",
            "text": rich_text_json(&t.text)}),
    }
}

fn peer_json(peer: &grammers_tl_types::enums::Peer) -> Json {
    use grammers_tl_types::enums::Peer as P;
    match peer {
        P::User(t) => json!({"__type__": "PeerUser",
            "user_id": t.user_id}),
        P::Chat(t) => json!({"__type__": "PeerChat",
            "chat_id": t.chat_id}),
        P::Channel(t) => json!({"__type__": "PeerChannel",
            "channel_id": t.channel_id}),
    }
}

/// Real media dict for the Python sidecar _Media (kind/id/access_hash/
/// file_reference/mime/size/attributes/thumbs/...), never a stub string.
fn media_json(media: &grammers_client::media::Media) -> Json {
    use grammers_client::media::Media as M;
    match media {
        M::Photo(photo) => photo_json(&photo.raw),
        M::Document(doc) => document_json(&doc.raw, document_kind(&doc.raw)),
        M::Sticker(sticker) => {
            let mut out = document_json(&sticker.document.raw, "sticker");
            if let Some(obj) = out.as_object_mut() {
                obj.insert("alt".into(), json!(sticker.emoji()));
                obj.insert("animated".into(), json!(sticker.is_animated()));
            }
            out
        }
        M::Contact(c) => json!({"kind": "contact", "phone_number": c.phone_number(),
            "first_name": c.first_name(), "last_name": c.last_name(), "vcard": c.vcard(),
            "user_id": c.raw.user_id}),
        M::Poll(p) => json!({"kind": "poll", "id": p.raw.id, "quiz": p.is_quiz(),
            "closed": p.closed(), "total_voters": p.total_voters()}),
        M::Geo(g) => json!({"kind": "geo", "lat": g.latitue(), "long": g.longitude(),
            "accuracy_radius": g.accuracy_radius()}),
        M::Dice(d) => json!({"kind": "dice", "emoticon": d.emoji(), "value": d.value()}),
        M::Venue(v) => json!({"kind": "venue", "title": v.title(), "address": v.address(),
            "provider": v.provider(), "venue_id": v.venue_id(), "venue_type": v.venue_type()}),
        M::GeoLive(g) => json!({"kind": "geo_live", "heading": g.heading(), "period": g.period(),
            "proximity_notification_radius": g.proximity_notification_radius()}),
        M::WebPage(w) => {
            let mut value = webpage_json(&w.raw.webpage);
            value["webpage"] = webpage_json(&w.raw.webpage);
            value
        }
        _ => json!({"kind": "media"}),
    }
}

fn reply_json(msg: &grammers_client::message::Message) -> Json {
    match msg.reply_header() {
        Some(grammers_tl_types::enums::MessageReplyHeader::Header(h)) => json!({
            "msg_id": h.reply_to_msg_id,
            "top_id": h.reply_to_top_id,
            "quote": h.quote_text,
            "quote_offset": h.quote_offset,
            "forum_topic": h.forum_topic,
        }),
        _ => Json::Null,
    }
}

fn message_json(msg: &grammers_client::message::Message) -> Json {
    let media_value = match &msg.raw {
        grammers_tl_types::enums::Message::Message(raw) => raw.media
            .as_ref().map(raw_media_json).unwrap_or(Json::Null),
        _ => msg.media().as_ref().map(media_json)
            .unwrap_or(Json::Null),
    };
    let kind = media_value.get("kind").and_then(Json::as_str).unwrap_or("").to_string();
    let slot = |name: &str| {
        if kind == name { media_value.clone() } else { Json::Null }
    };
    let entities: Vec<Json> = msg.fmt_entities()
        .map(|list| list.iter().map(entity_json).collect())
        .unwrap_or_default();
    let fwd = msg.forward_header().and_then(|h| match h {
        grammers_tl_types::enums::MessageFwdHeader::Header(h) => Some(json!({
            "channel_post": h.channel_post,
            "from_id": h.from_id.as_ref().map(|p| peer_bare(p)),
            "from_kind": h.from_id.as_ref().map(|p| peer_kind_name(p)),
            "from_name": h.from_name,
            "date": h.date,
        })),
    });
    let reply = reply_json(msg);
    let (is_channel, is_group) = match msg.peer() {
        Some(peer) => {
            let entity = entity_json_peer(peer);
            let megagroup = entity.get("megagroup").and_then(Json::as_bool).unwrap_or(false);
            let broadcast = entity.get("broadcast").and_then(Json::as_bool).unwrap_or(false);
            match msg.peer_id().kind() {
                PeerKind::Channel => (broadcast, megagroup),
                PeerKind::Chat => (false, true),
                PeerKind::User => (false, false),
            }
        }
        None => (msg.peer_id().kind() == PeerKind::Channel, false),
    };
    json!({
        "id": msg.id(),
        "chat_id": msg.peer_id().bot_api_dialog_id().unwrap_or(0),
        "sender_id": msg.sender_id().and_then(|p| p.bare_id()).unwrap_or(0),
        "text": msg.text(),
        "raw_text": msg.text(),
        // Rich messages have no plain text/entities: html_text is
        // serialized from the rich blocks, never empty for them.
        "html_text": match msg.rich_message() {
            Some(rich) => inline::rich_message_to_html(rich),
            None => msg.html_text(),
        },
        "rich_html": msg.rich_message().map(inline::rich_message_to_html),
        "markdown_text": msg.markdown_text(),
        "entities": entities,
        "date": msg.date().as_second(),
        "edit_date": msg.edit_date().map(|d| d.as_second()),
        "outgoing": msg.outgoing(),
        "mentioned": msg.mentioned(),
        "pinned": msg.pinned(),
        "silent": msg.silent(),
        "post": msg.post(),
        "via_bot_id": msg.via_bot_id(),
        "views": msg.view_count(),
        "forwards": msg.forward_count(),
        "replies": msg.reply_count(),
        "reactions": msg.reaction_count(),
        "reply_to_msg_id": msg.reply_to_message_id(),
        "reply_to_top_id": reply.get("top_id").cloned().unwrap_or(Json::Null),
        "reply_to": reply,
        "grouped_id": msg.grouped_id(),
        "media": media_value,
        "noforwards": match &msg.raw {
            grammers_tl_types::enums::Message::Message(raw) =>
                raw.noforwards,
            _ => false,
        },
        "photo": slot("photo"),
        "video": slot("video"),
        "document": slot("document"),
        "audio": slot("audio"),
        "voice": slot("voice"),
        "sticker": slot("sticker"),
        "gif": slot("gif"),
        "fwd_from": fwd,
        "action": msg.action().map(|a| format!("{a:?}").split(['(', ' ']).next().unwrap_or("").to_string()),
        "rich_message": match &msg.raw {
            grammers_tl_types::enums::Message::Message(raw) => raw
                .rich_message.as_ref().map(rich_message_json),
            _ => None,
        },
        "is_channel": is_channel,
        "is_group": is_group,
        "is_private": !is_channel && !is_group,
        "sender": msg.sender().map(entity_json_peer),
        "chat": msg.peer().map(entity_json_peer),
    })
}


// ---------------------------------------------------------------------------
// Message spec: sidecar _msg_spec (parse_mode/entities/premium_emoji/
// reply_to/flags) -> plain text + TL entities. Premium emoji arrive as
// <tg-emoji emoji-id="ID">fallback</tg-emoji> (or the href form); the
// grammers HTML parser drops tg-emoji, so they are rewritten to
// tg://emoji?id= links first and converted back to CustomEmoji
// entities with parser-exact UTF-16 offsets. Without Premium (and
// convert_emoji not disabled) the tg://emoji link stays: that is the
// Telethon-MCUB downgrade.
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct ReplySpec {
    msg_id: Option<i32>,
    top_id: Option<i32>,
    quote: Option<String>,
    quote_offset: Option<i32>,
}

#[derive(Clone)]
struct MsgSpec {
    text: String,
    entities: Vec<grammers_tl_types::enums::MessageEntity>,
    reply: Option<ReplySpec>,
    silent: bool,
    link_preview: bool,
    background: bool,
    clear_draft: bool,
    invert_media: bool,
    noforwards: bool,
    schedule: Option<i32>,
    send_as: Option<Json>,
    effect: Option<i64>,
}

impl Default for MsgSpec {
    fn default() -> Self {
        MsgSpec {
            text: String::new(),
            entities: Vec::new(),
            reply: None,
            silent: false,
            link_preview: true,
            background: false,
            clear_draft: false,
            invert_media: false,
            noforwards: false,
            schedule: None,
            send_as: None,
            effect: None,
        }
    }
}

fn reply_spec_from(v: &Json) -> Option<ReplySpec> {
    let raw = v.get("reply_to")?;
    if raw.is_null() {
        return v.get("reply_to_msg_id").and_then(Json::as_i64)
            .map(|id| ReplySpec { msg_id: Some(id as i32), ..Default::default() });
    }
    if let Some(id) = raw.as_i64() {
        return Some(ReplySpec { msg_id: Some(id as i32), ..Default::default() });
    }
    let msg_id = raw.get("msg_id").and_then(Json::as_i64)
        .or_else(|| v.get("reply_to_msg_id").and_then(Json::as_i64));
    let top_id = raw.get("top_id").and_then(Json::as_i64);
    let quote = raw.get("quote").and_then(Json::as_str).filter(|q| !q.is_empty()).map(str::to_string);
    if msg_id.is_none() && top_id.is_none() {
        return None;
    }
    Some(ReplySpec {
        msg_id: msg_id.map(|i| i as i32),
        top_id: top_id.map(|i| i as i32),
        quote,
        quote_offset: raw.get("quote_offset").and_then(Json::as_i64).map(|i| i as i32),
    })
}

impl ReplySpec {
    fn to_tl(&self) -> Option<grammers_tl_types::enums::InputReplyTo> {
        let msg_id = self.msg_id.or(self.top_id)?;
        Some(grammers_tl_types::enums::InputReplyTo::Message(
            grammers_tl_types::types::InputReplyToMessage {
                reply_to_msg_id: msg_id,
                top_msg_id: self.top_id,
                reply_to_peer_id: None,
                quote_text: self.quote.clone(),
                quote_entities: None,
                quote_offset: self.quote_offset,
                monoforum_peer_id: None,
                todo_item_id: None,
                poll_option: None,
                quote_rich: None,
            },
        ))
    }
    fn needs_raw(&self) -> bool {
        self.quote.is_some() || self.top_id.is_some()
    }
}

/// <tg-emoji emoji-id="ID">fb</tg-emoji> / <emoji document_id="ID">fb
/// </emoji> -> <a href="tg://emoji?id=ID">fb</a>; <tg-spoiler>/<spoiler>
/// -> <details> (the only spoiler form the grammers parser knows).
fn preprocess_premium_html(html: &str) -> String {
    let mut out = html
        .replace("<tg-spoiler>", "<details>")
        .replace("</tg-spoiler>", "</details>")
        .replace("<spoiler>", "<details>")
        .replace("</spoiler>", "</details>");
    for (open, close) in [("<tg-emoji", "</tg-emoji>"), ("<emoji", "</emoji>")] {
        loop {
            let Some(start) = out.find(open) else { break };
            let Some(tag_end) = out[start..].find('>') else { break };
            let tag = &out[start..start + tag_end];
            let id = ["emoji-id=\"", "emoji-id='", "document_id=\"", "document_id='", "id=\"", "id='"]
                .iter()
                .find_map(|key| {
                    let pos = tag.find(key)? + key.len();
                    let rest = &tag[pos..];
                    let end = rest.find(['"', '\''])?;
                    Some(rest[..end].to_string())
                })
                .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
            let Some(id) = id else {
                // Not a premium tag we understand: leave it for the parser.
                break;
            };
            let replacement = format!("<a href=\"tg://emoji?id={id}\">");
            out.replace_range(start..start + tag_end + 1, &replacement);
            if let Some(close_pos) = out[start..].find(close) {
                out.replace_range(start + close_pos..start + close_pos + close.len(), "</a>");
            }
        }
    }
    out
}

/// tg://emoji?id=N TextUrl entities -> CustomEmoji (Premium or
/// convert_emoji=false); otherwise the link downgrade stays.
fn convert_premium_entities(
    entities: Vec<grammers_tl_types::enums::MessageEntity>,
    premium: bool,
    convert_emoji: Option<bool>,
) -> Vec<grammers_tl_types::enums::MessageEntity> {
    use grammers_tl_types::{enums::MessageEntity as E, types as t};
    let convert = convert_emoji.unwrap_or(!premium);
    if convert && !premium {
        return entities;
    }
    entities.into_iter().map(|e| match e {
        E::TextUrl(ref link) => {
            let id = link.url.strip_prefix("tg://emoji?id=")
                .and_then(|id| id.parse::<i64>().ok());
            match id {
                Some(document_id) => E::CustomEmoji(t::MessageEntityCustomEmoji {
                    offset: link.offset,
                    length: link.length,
                    document_id,
                }),
                None => e,
            }
        }
        other => other,
    }).collect()
}

fn utf16_slice(text: &str, offset: usize, length: usize) -> Option<String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let slice = units.get(offset..offset + length)?;
    String::from_utf16(slice).ok()
}

/// premium_emoji spec entries -> entities, only where the fallback
/// really sits at that UTF-16 offset (markdown offsets are raw-based).
fn premium_spec_entities(
    arr: &Json,
    plain: &str,
    premium: bool,
    convert_emoji: Option<bool>,
) -> Vec<grammers_tl_types::enums::MessageEntity> {
    use grammers_tl_types::{enums::MessageEntity as E, types as t};
    let mut out = Vec::new();
    let Some(items) = arr.as_array() else { return out };
    let convert = convert_emoji.unwrap_or(!premium);
    for item in items {
        let Some(document_id) = item.get("document_id").and_then(Json::as_i64) else { continue };
        let offset = item.get("offset").and_then(Json::as_i64).unwrap_or(-1);
        let length = item.get("length").and_then(Json::as_i64).unwrap_or(0);
        if offset < 0 || length <= 0 {
            continue;
        }
        if let Some(fallback) = item.get("fallback").and_then(Json::as_str) {
            if utf16_slice(plain, offset as usize, length as usize).as_deref() != Some(fallback) {
                continue;
            }
        }
        if premium || !convert {
            out.push(E::CustomEmoji(t::MessageEntityCustomEmoji {
                offset: offset as i32,
                length: length as i32,
                document_id,
            }));
        } else {
            out.push(E::TextUrl(t::MessageEntityTextUrl {
                offset: offset as i32,
                length: length as i32,
                url: format!("tg://emoji?id={document_id}"),
            }));
        }
    }
    out
}

fn dedupe_entities(
    entities: Vec<grammers_tl_types::enums::MessageEntity>,
) -> Vec<grammers_tl_types::enums::MessageEntity> {
    let mut seen = std::collections::HashSet::new();
    entities.into_iter().filter(|e| {
        let key = format!("{:?}", entity_json(e));
        seen.insert(key)
    }).collect()
}

fn looks_like_html(text: &str) -> bool {
    ["<b>", "<i>", "<u>", "<s>", "<code>", "<pre", "<a ", "<blockquote",
     "<tg-emoji", "<emoji", "<spoiler", "<tg-spoiler", "<details"]
        .iter().any(|tag| text.contains(tag))
}

fn looks_like_markdown(text: &str) -> bool {
    text.contains("**") || text.contains("__") || text.contains("```")
        || text.contains("~~") || text.contains("](")
}

/// Build a MsgSpec from a sidecar spec dict / action / output extra.
/// `html_override` carries button rows already appended to the HTML.
fn spec_from_json(v: &Json, premium: bool, html_override: Option<&str>) -> MsgSpec {
    let parse_mode = v.get("parse_mode").and_then(Json::as_str).unwrap_or("html").to_lowercase();
    let raw = v.get("raw_text").and_then(Json::as_str)
        .or_else(|| v.get("text").and_then(Json::as_str))
        .unwrap_or_default();
    let html = html_override
        .map(str::to_string)
        .or_else(|| v.get("html").and_then(Json::as_str).map(str::to_string))
        .unwrap_or_else(|| raw.to_string());
    let convert_emoji = v.get("convert_emoji").and_then(Json::as_bool);
    let (text, mut entities) = match parse_mode.as_str() {
        "none" | "plain" | "text" => (raw.to_string(), Vec::new()),
        "markdown" | "md" => {
            let (text, entities) = grammers_client::parsers::parse_markdown_message(raw);
            (text, entities)
        }
        "auto" if !looks_like_html(raw) && looks_like_markdown(raw) => {
            let (text, entities) = grammers_client::parsers::parse_markdown_message(raw);
            (text, entities)
        }
        "auto" if !looks_like_html(raw) && html_override.is_none() => {
            // Sidecar html is escaped plain text here; raw is the text.
            (raw.to_string(), Vec::new())
        }
        _ => {
            let (text, entities) =
                grammers_client::parsers::parse_html_message(&preprocess_premium_html(&html));
            // Never ship raw markup: if the parser left known tags
            // in the text (rich tags it does not know), convert and
            // reparse; as a last resort strip to plain text.
            if looks_like_html(&text) {
                let converted = inline::rich_html_to_plain_html(&html);
                let (text2, entities2) = grammers_client::parsers::parse_html_message(
                    &preprocess_premium_html(&converted));
                if looks_like_html(&text2) {
                    (inline::html_to_plain(&converted), Vec::new())
                } else {
                    (text2, convert_premium_entities(entities2, premium, convert_emoji))
                }
            } else {
                (text, convert_premium_entities(entities, premium, convert_emoji))
            }
        }
    };
    if let Some(arr) = v.get("entities") {
        entities.extend(entities_from_json(arr));
    }
    if let Some(arr) = v.get("premium_emoji") {
        entities.extend(premium_spec_entities(arr, &text, premium, convert_emoji));
    }
    let schedule = v.get("schedule").and_then(|s| {
        s.as_i64().or_else(|| s.get("date").and_then(Json::as_i64))
    }).filter(|s| *s > 0).map(|s| s as i32);
    MsgSpec {
        text,
        entities: dedupe_entities(entities),
        reply: reply_spec_from(v),
        silent: v.get("silent").and_then(Json::as_bool).unwrap_or(false),
        link_preview: v.get("link_preview").and_then(Json::as_bool).unwrap_or(true),
        background: v.get("background").and_then(Json::as_bool).unwrap_or(false),
        clear_draft: v.get("clear_draft").and_then(Json::as_bool).unwrap_or(false),
        invert_media: v.get("invert_media").and_then(Json::as_bool).unwrap_or(false),
        noforwards: v.get("noforwards").and_then(Json::as_bool).unwrap_or(false),
        schedule,
        send_as: v.get("send_as").cloned().filter(|s| !s.is_null()),
        effect: v.get("effect").and_then(|e| {
            e.as_i64().or_else(|| e.get("id").and_then(Json::as_i64))
        }),
    }
}

fn spec_from_output(o: &pymodules::PyOutput, premium: bool, html_override: Option<&str>) -> MsgSpec {
    // PyOutput.extra is the whole output JSON incl. the spec fields.
    let mut spec = spec_from_json(&o.extra, premium, html_override);
    if o.extra.get("parse_mode").is_none() {
        if let Some(mode) = &o.parse_mode {
            let mut v = o.extra.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("parse_mode".into(), json!(mode));
                obj.insert("entities".into(), o.entities.clone());
                obj.insert("premium_emoji".into(), o.premium_emoji.clone());
                obj.insert("reply_to".into(), o.reply_to.clone());
                obj.insert("html".into(), json!(o.html));
                obj.insert("raw_text".into(), json!(o.raw_text));
                obj.insert("silent".into(), json!(o.silent));
                if let Some(lp) = o.link_preview {
                    obj.insert("link_preview".into(), json!(lp));
                }
            }
            spec = spec_from_json(&v, premium, html_override);
        }
    }
    spec
}

impl MsgSpec {
    fn needs_raw_send(&self) -> bool {
        self.reply.as_ref().map(|r| r.needs_raw()).unwrap_or(false)
            || self.noforwards
            || self.send_as.is_some()
            || self.effect.is_some()
    }

    fn input_message(&self) -> InputMessage {
        let mut msg = InputMessage::new()
            .text(&self.text)
            .fmt_entities(self.entities.iter().cloned())
            .link_preview(self.link_preview)
            .silent(self.silent)
            .background(self.background)
            .clear_draft(self.clear_draft)
            .invert_media(self.invert_media);
        if let Some(reply) = &self.reply {
            if let Some(msg_id) = reply.msg_id {
                msg = msg.reply_to(Some(msg_id));
            }
        }
        if let Some(schedule) = self.schedule {
            msg = msg.schedule_date(Some(
                std::time::UNIX_EPOCH + Duration::from_secs(schedule as u64),
            ));
        }
        msg
    }
}

fn random_id() -> i64 {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0));
    static COUNTER: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    hasher.write_u64(COUNTER.fetch_add(0x9e37_79b9_7f4a_7c15,
        std::sync::atomic::Ordering::Relaxed));
    let id = hasher.finish() as i64;
    if id == 0 { 1 } else { id }
}

/// Sent message(s) out of an Updates envelope: full message_json when
/// the message itself is present, id-only otherwise.
fn sent_messages_json(updates: &grammers_tl_types::enums::Updates, chat_id: i64) -> Vec<Json> {
    use grammers_tl_types::enums::{Message as TlMessage, Update as TlUpdate, Updates as U};
    let mut out = Vec::new();
    fn message_entry(m: &TlMessage, chat_id: i64) -> Option<Json> {
        if let TlMessage::Message(t) = m {
            Some(json!({
                "id": t.id,
                "chat_id": chat_id,
                "text": t.message,
                "raw_text": t.message,
                "entities": t.entities.as_deref().unwrap_or(&[]).iter().map(entity_json).collect::<Vec<_>>(),
                "date": t.date,
                "outgoing": t.out,
                "grouped_id": t.grouped_id,
            }))
        } else {
            None
        }
    }
    match updates {
        U::UpdateShortSentMessage(t) => out.push(json!({
            "id": t.id, "chat_id": chat_id, "date": t.date, "outgoing": t.out,
            "entities": t.entities.as_deref().unwrap_or(&[]).iter().map(entity_json).collect::<Vec<_>>(),
        })),
        U::UpdateShortMessage(t) => out.push(json!({"id": t.id, "chat_id": chat_id, "date": t.date})),
        U::UpdateShortChatMessage(t) => out.push(json!({"id": t.id, "chat_id": chat_id, "date": t.date})),
        U::Combined(t) => {
            for update in &t.updates {
                match update {
                    TlUpdate::NewMessage(u) => out.extend(message_entry(&u.message, chat_id)),
                    TlUpdate::NewChannelMessage(u) => out.extend(message_entry(&u.message, chat_id)),
                    TlUpdate::MessageId(u) => out.push(json!({"id": u.id, "chat_id": chat_id})),
                    _ => {}
                }
            }
        }
        U::Updates(t) => {
            for update in &t.updates {
                match update {
                    TlUpdate::NewMessage(u) => out.extend(message_entry(&u.message, chat_id)),
                    TlUpdate::NewChannelMessage(u) => out.extend(message_entry(&u.message, chat_id)),
                    TlUpdate::MessageId(u) => out.push(json!({"id": u.id, "chat_id": chat_id})),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    out
}

async fn resolve_send_as(
    client: &Client,
    ctx: &ActionCtx,
    spec: &MsgSpec,
) -> Result<Option<grammers_tl_types::enums::InputPeer>, String> {
    match &spec.send_as {
        None => Ok(None),
        Some(v) => {
            let peer_ref = resolve_peer_ref(client, &ctx.session, v).await?;
            Ok(Some(peer_ref.into()))
        }
    }
}

/// Raw messages.sendMessage/sendMedia with the full spec (quote/top/
/// send_as/effect/noforwards), which InputMessage cannot carry.
async fn raw_send(
    client: &Client,
    ctx: &ActionCtx,
    peer_ref: PeerRef,
    spec: &MsgSpec,
    media: Option<grammers_tl_types::enums::InputMedia>,
    rich: Option<grammers_tl_types::enums::InputRichMessage>,
) -> Result<Json, String> {
    use grammers_tl_types::functions::messages as f;
    let chat_id = peer_ref.id.bot_api_dialog_id().unwrap_or(0);
    let peer: grammers_tl_types::enums::InputPeer = peer_ref.into();
    let send_as = resolve_send_as(client, ctx, spec).await?;
    let updates = if let Some(media) = media {
        api_gate("SendMedia")?;
        client.invoke(&f::SendMedia {
            silent: spec.silent,
            background: spec.background,
            clear_draft: spec.clear_draft,
            noforwards: spec.noforwards,
            update_stickersets_order: false,
            invert_media: spec.invert_media,
            allow_paid_floodskip: false,
            peer,
            reply_to: spec.reply.as_ref().and_then(|r| r.to_tl()),
            media,
            message: spec.text.clone(),
            random_id: random_id(),
            reply_markup: None,
            entities: if spec.entities.is_empty() { None } else { Some(spec.entities.clone()) },
            schedule_date: spec.schedule,
            schedule_repeat_period: None,
            send_as,
            quick_reply_shortcut: None,
            effect: spec.effect,
            allow_paid_stars: None,
            suggested_post: None,
        }).await.map_err(|e| e.to_string())?
    } else {
        api_gate("SendMessage")?;
        client.invoke(&f::SendMessage {
            no_webpage: !spec.link_preview,
            silent: spec.silent,
            background: spec.background,
            clear_draft: spec.clear_draft,
            noforwards: spec.noforwards,
            update_stickersets_order: false,
            invert_media: spec.invert_media,
            allow_paid_floodskip: false,
            peer,
            reply_to: spec.reply.as_ref().and_then(|r| r.to_tl()),
            message: spec.text.clone(),
            random_id: random_id(),
            reply_markup: None,
            entities: if spec.entities.is_empty() { None } else { Some(spec.entities.clone()) },
            schedule_date: spec.schedule,
            schedule_repeat_period: None,
            send_as,
            quick_reply_shortcut: None,
            effect: spec.effect,
            allow_paid_stars: None,
            suggested_post: None,
            rich_message: rich,
        }).await.map_err(|e| e.to_string())?
    };
    let sent = sent_messages_json(&updates, chat_id);
    Ok(sent.into_iter().next().unwrap_or_else(|| json!({
        "id": 0, "chat_id": chat_id, "text": spec.text, "raw_text": spec.text,
    })))
}

/// Send with spec: fast InputMessage path, raw path when the spec
/// needs quote/top/send_as/effect/noforwards or carries media/rich.
async fn send_spec(
    client: &Client,
    ctx: &ActionCtx,
    peer_ref: PeerRef,
    spec: &MsgSpec,
    media: Option<grammers_tl_types::enums::InputMedia>,
    rich: Option<grammers_tl_types::enums::InputRichMessage>,
) -> Result<Json, String> {
    if media.is_none() && rich.is_none() && !spec.needs_raw_send() {
        api_gate("SendMessage")?;
        let sent = client.send_message(peer_ref, spec.input_message()).await
            .map_err(|e| e.to_string())?;
        return Ok(message_json(&sent));
    }
    raw_send(client, ctx, peer_ref, spec, media, rich).await
}

/// Raw messages.editMessage: media, rich, empty reply_markup removal.
async fn raw_edit(
    client: &Client,
    peer_ref: PeerRef,
    message_id: i32,
    spec: &MsgSpec,
    media: Option<grammers_tl_types::enums::InputMedia>,
    rich: Option<grammers_tl_types::enums::InputRichMessage>,
    remove_buttons: bool,
) -> Result<Json, String> {
    use grammers_tl_types::functions::messages as f;
    let chat_id = peer_ref.id.bot_api_dialog_id().unwrap_or(0);
    let peer: grammers_tl_types::enums::InputPeer = peer_ref.into();
    api_gate("EditMessage")?;
    let updates = client.invoke(&f::EditMessage {
        no_webpage: !spec.link_preview,
        invert_media: spec.invert_media,
        peer,
        id: message_id,
        message: Some(spec.text.clone()),
        media,
        reply_markup: if remove_buttons {
            Some(grammers_tl_types::enums::ReplyMarkup::ReplyInlineMarkup(
                grammers_tl_types::types::ReplyInlineMarkup { force_reply: false, rows: Vec::new() },
            ))
        } else {
            None
        },
        entities: if spec.entities.is_empty() { None } else { Some(spec.entities.clone()) },
        schedule_date: spec.schedule,
        schedule_repeat_period: None,
        quick_reply_shortcut_id: None,
        rich_message: rich,
    }).await.map_err(|e| e.to_string())?;
    let sent = sent_messages_json(&updates, chat_id);
    Ok(sent.into_iter().next().unwrap_or_else(|| json!({
        "id": message_id, "chat_id": chat_id, "text": spec.text, "raw_text": spec.text,
    })))
}

async fn resolve_peer_ref(
    client: &Client,
    session: &Arc<SqliteSession>,
    action: &Json,
) -> Result<PeerRef, String> {
    if let Some(raw) = action.get("invalid_entity").and_then(Json::as_str) {
        return Err(loader::cannot_find_entity(raw));
    }
    if let Some(username) = action.get("username").and_then(Json::as_str) {
        // Telethon validates the format locally: an invalid name
        // never reaches contacts.resolveUsername (USERNAME_INVALID
        // must not leak into chat as a raw RPC error).
        let Some(username) = loader::valid_username(username) else {
            return Err(loader::cannot_find_entity(username));
        };
        let peer = client
            .resolve_username(&username)
            .await
            .map_err(|_| loader::cannot_find_entity(&username))?
            .ok_or_else(|| loader::cannot_find_entity(&username))?;
        return peer
            .to_ref()
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| loader::cannot_find_entity(&username));
    }
    let chat_id = action.get("chat_id").and_then(Json::as_i64).unwrap_or(0);
    let peer_id = PeerId::from_bot_api_dialog_id(chat_id)
        .ok_or_else(|| format!("CHAT_ID_INVALID: {chat_id}"))?;
    Ok(session
        .peer_ref(peer_id)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| peer_id.to_ambient_ref()))
}

fn action_buttons(action: &Json) -> Vec<Vec<pymodules::PyButton>> {
    let mut rows = Vec::new();
    if let Some(arr) = action.get("buttons").and_then(Json::as_array) {
        for row in arr {
            let mut out = Vec::new();
            if let Some(buttons) = row.as_array() {
                for b in buttons {
                    let get = |k: &str| {
                        b.get(k).and_then(Json::as_str).map(str::to_string)
                    };
                    if let Some(text) = get("text") {
                        out.push(pymodules::PyButton {
                            text,
                            data: get("data"),
                            url: get("url"),
                            switch_inline: get("switch_inline"),
                            copy_text: get("copy_text"),
                            style: get("style"),
                            icon: get("icon"),
                            kind: get("kind"),
                            same_peer: b.get("same_peer").and_then(Json::as_bool).unwrap_or(false),
                            align: get("align"),
                            web_app_url: get("web_app_url"),
                            request_title: get("request_title"),
                            quiz: b.get("quiz").and_then(Json::as_bool).unwrap_or(false),
                            live_period: b.get("live_period").and_then(Json::as_i64),
                            resize: b.get("resize").and_then(Json::as_bool),
                            selective: b.get("selective").and_then(Json::as_bool),
                            extra: b.clone(),
                        });
                    }
                }
            }
            if !out.is_empty() {
                rows.push(out);
            }
        }
    }
    rows
}

fn py_keyboard(rows: &[Vec<pymodules::PyButton>]) -> inline::InlineKeyboard {
    let mut kb = inline::InlineKeyboard::new();
    for row in rows {
        let buttons = row
            .iter()
            .map(|b| {
                let mut btn = if let Some(url) = &b.web_app_url {
                    inline::InlineButton::web_app(b.text.clone(), url.clone())
                } else if let Some(url) = &b.url {
                    inline::InlineButton::url(b.text.clone(), url.clone())
                } else if let Some(q) = &b.switch_inline {
                    if b.same_peer {
                        inline::InlineButton::switch_current(b.text.clone(), q.clone())
                    } else {
                        inline::InlineButton::switch_inline(b.text.clone(), q.clone())
                    }
                } else if let Some(copy) = &b.copy_text {
                    inline::InlineButton::copy(b.text.clone(), copy.clone())
                } else {
                    inline::InlineButton::callback(
                        b.text.clone(),
                        b.data.clone().unwrap_or_default(),
                    )
                };
                if let Some(style) = b.style.as_deref().and_then(inline::ButtonStyle::parse) {
                    btn = btn.with_style(style);
                }
                if let Some(icon) = &b.icon {
                    btn = btn.with_emoji(icon.clone());
                }
                btn
            })
            .collect();
        kb = kb.row(buttons);
    }
    kb
}

/// Message HTML with module buttons appended as MCUB rich button rows.
fn py_html_with_buttons(html: &str, rows: &[Vec<pymodules::PyButton>]) -> String {
    if rows.is_empty() {
        return html.to_string();
    }
    let kb = py_keyboard(rows);
    let rich_rows = inline::keyboard_to_rich_rows(&kb);
    inline::append_rich_buttons(html, &rich_rows).unwrap_or_else(|_| html.to_string())
}

fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    let mut table = [255u8; 256];
    for (i, c) in b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
        .iter()
        .enumerate()
    {
        table[*c as usize] = i as u8;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for &c in s.as_bytes() {
        if c == b'=' || c.is_ascii_whitespace() {
            continue;
        }
        let v = table[c as usize];
        if v == 255 {
            return Err("invalid base64 file payload".into());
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

async fn materialize_file(action: &Json) -> Result<PathBuf, String> {
    if let Some(path) = action.get("file_path").and_then(Json::as_str) {
        if !path.is_empty() {
            return Ok(PathBuf::from(path));
        }
    }
    let name = action
        .get("file_name")
        .and_then(Json::as_str)
        .unwrap_or("file.bin")
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("file.bin")
        .to_string();
    let dir = std::env::temp_dir().join("rcub_py_files");
    tokio::fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}_{}", std::process::id(), name));
    if let Some(b64) = action.get("file_b64").and_then(Json::as_str) {
        tokio::fs::write(&path, b64_decode(b64)?)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(path);
    }
    if let Some(url) = action.get("file_url").and_then(Json::as_str) {
        // Module-supplied URL: SSRF guard (https, public addresses,
        // pinned DNS, re-validated redirects) in crate::fetch.
        crate::fetch::fetch_to_file_async(
            url.to_string(),
            path.clone(),
            crate::fetch::FetchOpts::new(64 * 1024 * 1024, 60),
        )
        .await
        .map_err(|e| format!("download {url} failed: {e}"))?;
        return Ok(path);
    }
    Err("send_file: no file_path/file_b64/file_url".into())
}


// ---------------------------------------------------------------------------
// Media payloads: media_kind / uploaded handles / attributes / thumb /
// album / download want_bytes. Payload shape is the sidecar
// _media_payload dict.
// ---------------------------------------------------------------------------

fn payload_str<'a>(v: &'a Json, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Json::as_str).filter(|s| !s.is_empty())
}

fn payload_bool(v: &Json, key: &str) -> bool {
    v.get(key).and_then(Json::as_bool).unwrap_or(false)
}

fn guess_mime(name: &str, kind: &str) -> String {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "tgs" => "application/x-tgsticker",
        "webm_sticker" => "video/webm",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" => "text/plain",
        _ => match kind {
            "voice" => "audio/ogg",
            "video" | "gif" | "animation" => "video/mp4",
            "audio" => "audio/mpeg",
            "sticker" => "image/webp",
            "photo" => "image/jpeg",
            _ => "application/octet-stream",
        },
    };
    mime.to_string()
}

fn is_image_name(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "bmp")
}

/// Sidecar attribute dicts -> TL DocumentAttribute, plus synthesized
/// attributes from media_kind/duration/size/title/performer/alt when
/// the payload did not spell them out.
fn build_attributes(
    payload: &Json,
    kind: &str,
    file_name: &str,
) -> Vec<grammers_tl_types::enums::DocumentAttribute> {
    use grammers_tl_types::{enums::DocumentAttribute as A, types as t};
    let mut out: Vec<A> = Vec::new();
    let has = |name: &str, list: &[A]| {
        list.iter().any(|a| matches!((name, a),
            ("video", A::Video(_)) | ("audio", A::Audio(_)) | ("sticker", A::Sticker(_))
            | ("filename", A::Filename(_)) | ("imagesize", A::ImageSize(_))
            | ("animated", A::Animated)))
    };
    if let Some(attrs) = payload.get("attributes").and_then(Json::as_array) {
        for attr in attrs {
            let get_i = |k: &str| attr.get(k).and_then(Json::as_i64).unwrap_or(0) as i32;
            let get_f = |k: &str| attr.get(k).and_then(Json::as_f64).unwrap_or(0.0);
            let get_b = |k: &str| attr.get(k).and_then(Json::as_bool).unwrap_or(false);
            match attr.get("type").and_then(Json::as_str).unwrap_or("") {
                "video" => out.push(A::Video(t::DocumentAttributeVideo {
                    round_message: get_b("round_message"),
                    supports_streaming: get_b("supports_streaming"),
                    nosound: get_b("nosound"),
                    duration: get_f("duration"),
                    w: get_i("w"),
                    h: get_i("h"),
                    preload_prefix_size: None,
                    video_start_ts: None,
                    video_codec: None,
                })),
                "audio" => out.push(A::Audio(t::DocumentAttributeAudio {
                    voice: get_b("voice"),
                    duration: get_i("duration"),
                    title: payload_str(attr, "title").map(str::to_string),
                    performer: payload_str(attr, "performer").map(str::to_string),
                    waveform: attr.get("waveform").and_then(Json::as_array)
                        .map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as u8)).collect()),
                })),
                "sticker" => out.push(A::Sticker(t::DocumentAttributeSticker {
                    mask: false,
                    alt: payload_str(attr, "alt").unwrap_or("").to_string(),
                    stickerset: grammers_tl_types::enums::InputStickerSet::Empty,
                    mask_coords: attr.get("mask_coords").and_then(|m| {
                        Some(grammers_tl_types::enums::MaskCoords::Coords(t::MaskCoords {
                            n: m.get("n")?.as_i64()? as i32,
                            x: m.get("x")?.as_f64()?,
                            y: m.get("y")?.as_f64()?,
                            zoom: m.get("zoom")?.as_f64()?,
                        }))
                    }),
                })),
                "filename" => out.push(A::Filename(t::DocumentAttributeFilename {
                    file_name: payload_str(attr, "file_name").unwrap_or(file_name).to_string(),
                })),
                "imagesize" => out.push(A::ImageSize(t::DocumentAttributeImageSize {
                    w: get_i("w"),
                    h: get_i("h"),
                })),
                "animated" => out.push(A::Animated),
                "hasstickers" => out.push(A::HasStickers),
                _ => {}
            }
        }
    }
    let duration = payload.get("duration").and_then(Json::as_f64);
    let width = payload.get("width").and_then(Json::as_i64).map(|n| n as i32);
    let height = payload.get("height").and_then(Json::as_i64).map(|n| n as i32);
    match kind {
        "video" | "gif" | "animation" => {
            if !has("video", &out) {
                out.push(A::Video(t::DocumentAttributeVideo {
                    round_message: payload_bool(payload, "video_note"),
                    supports_streaming: payload.get("supports_streaming")
                        .and_then(Json::as_bool).unwrap_or(true),
                    nosound: kind != "video",
                    duration: duration.unwrap_or(0.0),
                    w: width.unwrap_or(0),
                    h: height.unwrap_or(0),
                    preload_prefix_size: None,
                    video_start_ts: None,
                    video_codec: None,
                }));
            }
            if kind != "video" && !has("animated", &out) {
                out.push(A::Animated);
            }
        }
        "audio" | "voice" => {
            if !has("audio", &out) {
                out.push(A::Audio(t::DocumentAttributeAudio {
                    voice: kind == "voice" || payload_bool(payload, "voice_note"),
                    duration: duration.unwrap_or(0.0) as i32,
                    title: payload_str(payload, "title").map(str::to_string),
                    performer: payload_str(payload, "performer").map(str::to_string),
                    waveform: None,
                }));
            }
        }
        "sticker" => {
            if !has("sticker", &out) {
                out.push(A::Sticker(t::DocumentAttributeSticker {
                    mask: false,
                    alt: payload_str(payload, "alt").unwrap_or("").to_string(),
                    stickerset: grammers_tl_types::enums::InputStickerSet::Empty,
                    mask_coords: None,
                }));
            }
        }
        _ => {
            if let (Some(w), Some(h)) = (width, height) {
                if !has("imagesize", &out) {
                    out.push(A::ImageSize(t::DocumentAttributeImageSize { w, h }));
                }
            }
        }
    }
    if !file_name.is_empty() && !has("filename", &out) {
        out.push(A::Filename(t::DocumentAttributeFilename {
            file_name: file_name.to_string(),
        }));
    }
    out
}

fn file_reference_bytes(v: &Json) -> Vec<u8> {
    match v {
        Json::String(s) => b64_decode(s).unwrap_or_default(),
        Json::Array(items) => items.iter().filter_map(|x| x.as_u64().map(|n| n as u8)).collect(),
        _ => Vec::new(),
    }
}

/// media_ref {kind,id,access_hash,file_reference} or {chat_id,message_id}
/// -> InputMedia without re-uploading.
async fn media_ref_input(
    client: &Client,
    ctx: &ActionCtx,
    payload: &Json,
    reference: &Json,
) -> Result<Option<grammers_tl_types::enums::InputMedia>, String> {
    use grammers_tl_types::{enums::InputMedia as M, types as t};
    let spoiler = payload_bool(payload, "spoiler");
    let ttl = payload.get("ttl").and_then(Json::as_i64).map(|n| n as i32);
    if let (Some(chat_id), Some(message_id)) = (
        reference.get("chat_id").and_then(Json::as_i64),
        reference.get("message_id").and_then(Json::as_i64),
    ) {
        let peer_ref = resolve_peer_ref(client, &ctx.session, &json!({"chat_id": chat_id})).await?;
        api_gate("GetMessages")?;
        let messages = client.get_messages_by_id(peer_ref, &[message_id as i32]).await
            .map_err(|e| e.to_string())?;
        if let Some(Some(msg)) = messages.into_iter().next() {
            if let Some(media) = msg.media() {
                return Ok(media.to_raw_input_media());
            }
        }
        return Err("media_ref: message has no media".into());
    }
    let Some(id) = reference.get("id").and_then(Json::as_i64) else {
        return Ok(None);
    };
    let access_hash = reference.get("access_hash").and_then(Json::as_i64).unwrap_or(0);
    let file_reference = reference.get("file_reference")
        .map(file_reference_bytes).unwrap_or_default();
    let kind = reference.get("kind").and_then(Json::as_str).unwrap_or("document");
    if kind == "photo" {
        Ok(Some(M::Photo(t::InputMediaPhoto {
            spoiler,
            live_photo: false,
            id: grammers_tl_types::enums::InputPhoto::Photo(t::InputPhoto {
                id, access_hash, file_reference,
            }),
            ttl_seconds: ttl,
            video: None,
        })))
    } else {
        Ok(Some(M::Document(t::InputMediaDocument {
            spoiler,
            id: grammers_tl_types::enums::InputDocument::Document(t::InputDocument {
                id, access_hash, file_reference,
            }),
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: ttl,
            query: None,
        })))
    }
}

async fn upload_payload_file(
    client: &Client,
    payload: &Json,
) -> Result<(grammers_client::media::Uploaded, PathBuf, String, u64), String> {
    let path = materialize_file(payload).await?;
    let name = payload_str(payload, "file_name")
        .map(|n| n.rsplit(['/', '\\']).next().unwrap_or(n).to_string())
        .or_else(|| path.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| "file.bin".into());
    let size = tokio::fs::metadata(&path).await.map(|m| m.len()).unwrap_or(0);
    api_gate("UploadFile")?;
    let uploaded = client.upload_file(&path).await.map_err(|e| e.to_string())?;
    Ok((uploaded, path, name, size))
}

/// Build TL InputMedia from a sidecar media payload: webpage,
/// media_ref, uploaded_token handle, or a fresh upload with
/// media_kind/attributes/thumb/spoiler/ttl applied.
async fn build_input_media(
    client: &Client,
    ctx: &ActionCtx,
    payload: &Json,
) -> Result<grammers_tl_types::enums::InputMedia, String> {
    use grammers_tl_types::{enums::InputMedia as M, types as t};
    if let Some(webpage) = payload.get("webpage").filter(|w| !w.is_null()) {
        if let Some(url) = payload_str(webpage, "url") {
            return Ok(M::WebPage(t::InputMediaWebPage {
                force_large_media: payload_bool(webpage, "force_large_media"),
                force_small_media: payload_bool(webpage, "force_small_media"),
                optional: webpage.get("optional").and_then(Json::as_bool).unwrap_or(true),
                url: url.to_string(),
            }));
        }
    }
    if let Some(reference) = payload.get("media_ref").filter(|r| !r.is_null()) {
        if let Some(media) = media_ref_input(client, ctx, payload, reference).await? {
            return Ok(media);
        }
    }
    if let Some(input) = payload.get("media_input").filter(|r| !r.is_null()) {
        if let Some(media) = media_ref_input(client, ctx, payload, input).await? {
            return Ok(media);
        }
    }
    let kind = payload_str(payload, "media_kind").unwrap_or("auto").to_lowercase();
    let spoiler = payload_bool(payload, "spoiler");
    let ttl = payload.get("ttl").and_then(Json::as_i64).map(|n| n as i32);
    // uploaded_file handle from an earlier upload_file action.
    let (uploaded, _path, name, _size) =
        if let Some(token) = payload_str(payload, "uploaded_token") {
            match ctx.uploaded.lock().await.get(token).cloned() {
                Some(handle) => (handle.uploaded, handle.path, handle.name, handle.size),
                None => upload_payload_file(client, payload).await?,
            }
        } else {
            upload_payload_file(client, payload).await?
        };
    let force_document = payload_bool(payload, "force_document");
    let as_photo = !force_document
        && (kind == "photo" || (kind == "auto" && is_image_name(&name)));
    if as_photo {
        return Ok(M::UploadedPhoto(t::InputMediaUploadedPhoto {
            spoiler,
            live_photo: false,
            file: uploaded.raw,
            stickers: None,
            ttl_seconds: ttl,
            video: None,
        }));
    }
    let thumb = match payload.get("thumb").filter(|t| t.is_object()) {
        Some(thumb_payload) => {
            let (thumb_uploaded, _, _, _) = upload_payload_file(client, thumb_payload).await?;
            Some(thumb_uploaded.raw)
        }
        None => None,
    };
    let mime_type = payload_str(payload, "mime_type")
        .map(str::to_string)
        .unwrap_or_else(|| guess_mime(&name, &kind));
    Ok(M::UploadedDocument(t::InputMediaUploadedDocument {
        nosound_video: matches!(kind.as_str(), "gif" | "animation"),
        force_file: force_document || kind == "document",
        spoiler,
        file: uploaded.raw,
        thumb,
        mime_type,
        attributes: build_attributes(payload, &kind, &name),
        stickers: None,
        video_cover: None,
        video_timestamp: None,
        ttl_seconds: ttl,
    }))
}

fn media_payload_of(action: &Json) -> Json {
    if let Some(file) = action.get("file").filter(|f| f.is_object()) {
        return file.clone();
    }
    action.clone()
}

fn has_media_payload(action: &Json) -> bool {
    let payload = media_payload_of(action);
    ["file_path", "file_b64", "file_url", "uploaded_token", "media_ref", "media_input", "webpage"]
        .iter().any(|k| payload.get(k).map(|v| !v.is_null()).unwrap_or(false))
}

/// Album: messages.sendMultiMedia, caption spec on the first item.
async fn send_album(
    client: &Client,
    ctx: &ActionCtx,
    peer_ref: PeerRef,
    action: &Json,
    spec: &MsgSpec,
) -> Result<Json, String> {
    use grammers_tl_types::functions::messages as f;
    let files = action.get("files").and_then(Json::as_array)
        .ok_or("send_file album: no files")?;
    let mut multi = Vec::new();
    for (i, file) in files.iter().enumerate() {
        let media = build_input_media(client, ctx, file).await?;
        let cap_text = file.get("caption_text")
            .and_then(Json::as_str).map(str::to_string);
        let (message, entities) = match cap_text {
            Some(text) => {
                let ents = file.get("caption_entities")
                    .and_then(Json::as_array)
                    .map(|a| entities_from_json(&Json::Array(a.clone())))
                    .filter(|e| !e.is_empty());
                (text, ents)
            }
            None if i == 0 => (spec.text.clone(),
                if spec.entities.is_empty() { None }
                else { Some(spec.entities.clone()) }),
            None => (String::new(), None),
        };
        multi.push(grammers_tl_types::enums::InputSingleMedia::Media(grammers_tl_types::types::InputSingleMedia {
            media,
            random_id: random_id(),
            message,
            entities,
        }));
    }
    let chat_id = peer_ref.id.bot_api_dialog_id().unwrap_or(0);
    let peer: grammers_tl_types::enums::InputPeer = peer_ref.into();
    let send_as = resolve_send_as(client, ctx, spec).await?;
    api_gate("SendMultiMedia")?;
    let updates = client.invoke(&f::SendMultiMedia {
        silent: spec.silent,
        background: spec.background,
        clear_draft: spec.clear_draft,
        noforwards: spec.noforwards,
        update_stickersets_order: false,
        invert_media: spec.invert_media,
        allow_paid_floodskip: false,
        peer,
        reply_to: spec.reply.as_ref().and_then(|r| r.to_tl()),
        multi_media: multi,
        schedule_date: spec.schedule,
        send_as,
        quick_reply_shortcut: None,
        effect: spec.effect,
        allow_paid_stars: None,
    }).await.map_err(|e| e.to_string())?;
    Ok(json!({"messages": sent_messages_json(&updates, chat_id)}))
}

fn download_target(action: &Json, default_name: &str) -> PathBuf {
    // default_name comes from the document's file name: keep only
    // its final component, never let it walk out of the target dir.
    let safe_name = PathBuf::from(default_name)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "rcub_download.bin".to_string());
    if let Some(path) = payload_str(action, "path") {
        let path = PathBuf::from(path);
        if path.is_dir() || path.extension().is_none() && !path.exists() {
            return path.join(safe_name);
        }
        return path;
    }
    // Unique temp file per download: the old fixed
    // rcub_downloads/<file_name> path was shared by every download
    // of the same name, and grammers File::create truncates it
    // before the first chunk lands — a concurrent download (or a
    // reader of the previous one) then saw an empty/short file,
    // which surfaced as e.g. «Манифест: пустой модуль» on .im.
    static DOWNLOAD_SEQ: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0);
    let seq = DOWNLOAD_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let unique = match safe_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => format!(
            "{stem}-{}-{nanos}-{seq}.{ext}",
            std::process::id()),
        _ => format!("{safe_name}-{}-{nanos}-{seq}", std::process::id()),
    };
    std::env::temp_dir().join("rcub_downloads").join(unique)
}

async fn finish_download(path: &PathBuf, want_bytes: bool) -> Result<Json, String> {
    // A 0-byte result is a failed download, not data: report it
    // instead of handing b""/an empty path to the module, where it
    // turned into misleading errors downstream (empty manifest).
    let len = tokio::fs::metadata(path).await
        .map(|m| m.len()).unwrap_or(0);
    if len == 0 {
        return Err(format!(
            "download_media: downloaded 0 bytes to {}",
            path.to_string_lossy()));
    }
    if want_bytes {
        let bytes = tokio::fs::read(path).await.map_err(|e| e.to_string())?;
        if bytes.is_empty() {
            return Err(format!(
                "download_media: downloaded 0 bytes to {}",
                path.to_string_lossy()));
        }
        Ok(json!({
            "data_b64": b64_encode(&bytes),
            "path": path.to_string_lossy(),
            "size": bytes.len(),
        }))
    } else {
        Ok(json!(path.to_string_lossy()))
    }
}

// ---------------------------------------------------------------------------
// Resilient media download (upload.getFile), replacing grammers'
// Client::download_media / iter_download in the core.
//
// Root cause of «download_media: got N bytes, expected M» (fewer
// bytes than expected): grammers 0.12 treats ANY chunk shorter
// than the requested limit as EOF (`bytes.len() < limit` sets
// done) and advances the offset by `limit`, not by the bytes
// actually returned. A short non-final chunk (server/CDN-side
// part smaller than 512 KiB) therefore truncated the file while
// download_media still returned Ok, and our strict size check
// then failed the whole download with no retry. Its >10 MiB
// concurrent path additionally pre-sized the file with set_len
// and never verified per-chunk lengths, so holes passed the size
// check as zeros. A FileCdnRedirect panicked the process.
//
// Here: sequential getFile with precise=true, cdn_supported=false
// (the master DC serves the file; a redirect despite that is a
// bounded-retry error, never a panic or a silent truncation).
// The offset advances by the bytes actually received, a short
// chunk is not EOF while more is expected (or size is unknown:
// only an empty reply ends the file), transient errors and
// empty replies retry the SAME offset, FILE_MIGRATE switches DC
// and AUTH_KEY_UNREGISTERED copies auth to the file DC, both
// resuming at the same offset. If the server persistently
// answers empty before the metadata size, the file it actually
// has is whole-but-smaller (stale/progressive size metadata):
// accept it instead of failing got != expected. A persistent
// empty reply at offset 0 with a known non-zero size still fails.
// ---------------------------------------------------------------------------

const DOWNLOAD_CHUNK_BYTES: u64 = 512 * 1024;
/// precise=true alignment for upload.getFile offset/limit.
const DOWNLOAD_ALIGN_BYTES: u64 = 1024;
/// A getFile part must stay inside one 1 MiB window.
const DOWNLOAD_WINDOW_BYTES: u64 = 1024 * 1024;
/// Empty/no-progress replies at one offset before EOF is believed.
const DOWNLOAD_EMPTY_REPLIES: u32 = 3;
/// Transient-error retries at one offset.
const DOWNLOAD_ERROR_RETRIES: u32 = 5;

/// Next getFile request for `offset` bytes already written:
/// (request_offset, limit, skip). The request offset is floored
/// to the 1 KiB precise alignment — a short chunk may have left
/// `offset` unaligned, so the aligned prefix is re-fetched and
/// `skip` bytes of the reply are already on disk. The limit is
/// 1 KiB-aligned, capped at the 1 MiB window end and, when the
/// size is known, at the remaining bytes rounded up.
fn download_chunk_plan(
    offset: u64,
    expected: Option<u64>,
) -> Option<(i64, i32, u64)> {
    if let Some(expected) = expected {
        if offset >= expected {
            return None;
        }
    }
    let request_offset = offset & !(DOWNLOAD_ALIGN_BYTES - 1);
    let skip = offset - request_offset;
    let window_left =
        DOWNLOAD_WINDOW_BYTES - (request_offset % DOWNLOAD_WINDOW_BYTES);
    let mut limit = (skip + DOWNLOAD_CHUNK_BYTES).min(window_left);
    if let Some(expected) = expected {
        let remaining = skip + (expected - offset);
        let remaining = remaining.div_ceil(DOWNLOAD_ALIGN_BYTES)
            * DOWNLOAD_ALIGN_BYTES;
        limit = limit.min(remaining);
    }
    // skip + chunk need not be aligned; the limit itself must be.
    let limit = limit.div_ceil(DOWNLOAD_ALIGN_BYTES) * DOWNLOAD_ALIGN_BYTES;
    let limit = limit.max(DOWNLOAD_ALIGN_BYTES).min(window_left);
    Some((request_offset as i64, limit as i32, skip))
}

/// Bytes of a reply chunk to append: everything past the
/// re-fetched aligned prefix, truncated at the known size so a
/// reply longer than the metadata cannot overrun the file.
fn download_accept_len(
    offset: u64,
    expected: Option<u64>,
    skip: u64,
    chunk_len: usize,
) -> usize {
    let available = (chunk_len as u64).saturating_sub(skip);
    let available = match expected {
        Some(expected) => available.min(expected.saturating_sub(offset)),
        None => available,
    };
    available as usize
}

#[derive(Debug, PartialEq, Eq)]
enum DownloadEmpty {
    /// Ask again at the same offset: one empty reply may be a
    /// truncated stream, not EOF.
    Retry,
    /// EOF confirmed: accept what is on disk, even when it is
    /// smaller than the metadata size.
    Accept,
    /// Nothing at all arrived for a known non-zero file.
    Fail,
}

fn download_empty_decision(
    offset: u64,
    expected: Option<u64>,
    hint: Option<u64>,
    empty_streak: u32,
) -> DownloadEmpty {
    // An empty reply is only suspicious while bytes are still
    // owed: below the trusted size, or below the approximate
    // size hint (photo/thumbnail metadata). At or past it, it
    // is plain EOF and is believed at once, with no retry delay
    // on every ordinary download.
    let owed = expected.is_some_and(|size| offset < size)
        || (expected.is_none()
            && hint.is_some_and(|size| offset < size));
    if owed && empty_streak < DOWNLOAD_EMPTY_REPLIES {
        DownloadEmpty::Retry
    } else if offset > 0 || expected.is_none_or(|size| size == 0) {
        DownloadEmpty::Accept
    } else {
        DownloadEmpty::Fail
    }
}

fn download_retry_delay(streak: u32) -> Duration {
    let shift = streak.saturating_sub(1).min(4);
    Duration::from_millis((250u64 << shift).min(4000))
}

fn download_error_is_transient(
    error: &grammers_client::InvocationError,
) -> bool {
    use grammers_client::InvocationError as E;
    match error {
        E::Io(_) | E::Transport(_) => true,
        E::Rpc(rpc) => {
            rpc.code >= 500
                || rpc.name.contains("TIMEOUT")
                || rpc.name.contains("INTERDC")
                || rpc.name.starts_with("NETWORK")
        }
        _ => false,
    }
}

/// AUTH_KEY_UNREGISTERED on the file DC: export auth from the
/// home DC and import it there (what grammers does internally;
/// copy_auth_to_dc is crate-private), then resume the download.
async fn download_copy_auth(client: &Client, dc_id: i32) -> Result<(), String> {
    use grammers_tl_types::functions as f;
    let exported = client
        .invoke(&f::auth::ExportAuthorization { dc_id })
        .await
        .map_err(|e| format!("download_media: export auth to DC {dc_id}: {e}"))?;
    let grammers_tl_types::enums::auth::ExportedAuthorization::Authorization(
        exported,
    ) = exported;
    client
        .invoke_in_dc(
            dc_id,
            &f::auth::ImportAuthorization {
                id: exported.id,
                bytes: exported.bytes,
            },
        )
        .await
        .map_err(|e| format!("download_media: import auth to DC {dc_id}: {e}"))?;
    Ok(())
}

/// Download `downloadable` to `path`, resuming by offset as
/// described above. `expected` is the trusted metadata size
/// (documents); pass None for photos/thumbs/profile photos,
/// whose metadata size is only approximate. Returns the number
/// of bytes written, which may be smaller than `expected` when
/// the server confirms EOF early.
async fn download_media_resilient<D>(
    client: &Client,
    downloadable: &D,
    path: &std::path::Path,
    expected: Option<u64>,
) -> Result<u64, String>
where
    D: grammers_client::media::Downloadable,
{
    use tokio::io::AsyncWriteExt as _;
    // Embedded thumbnail bytes: no request, already whole.
    if let Some(data) = downloadable.to_data() {
        tokio::fs::write(path, &data)
            .await
            .map_err(|e| format!("download_media: write {}: {e}",
                path.to_string_lossy()))?;
        return Ok(data.len() as u64);
    }
    let Some(location) = downloadable.to_raw_input_location() else {
        return Err("download_media: media not downloadable".into());
    };
    let mut file = tokio::fs::File::create(path)
        .await
        .map_err(|e| format!("download_media: create {}: {e}",
            path.to_string_lossy()))?;
    let hint = downloadable.size()
        .filter(|size| *size > 0).map(|size| size as u64);
    let mut offset: u64 = 0;
    let mut empty_streak: u32 = 0;
    let mut error_streak: u32 = 0;
    let mut dc_id = downloadable.dc_id();
    let mut auth_copied_to: Option<i32> = None;
    let mut migrate_hops: u32 = 0;
    loop {
        let Some((request_offset, limit, skip)) =
            download_chunk_plan(offset, expected)
        else {
            break;
        };
        let request = grammers_tl_types::functions::upload::GetFile {
            precise: true,
            cdn_supported: false,
            location: location.clone(),
            offset: request_offset,
            limit,
        };
        let result = match dc_id {
            Some(dc) => client.invoke_in_dc(dc, &request).await,
            None => client.invoke(&request).await,
        };
        match result {
            Ok(grammers_tl_types::enums::upload::File::File(part)) => {
                let write_len = download_accept_len(
                    offset, expected, skip, part.bytes.len());
                if write_len == 0 {
                    // Empty reply, or only the already-written
                    // aligned prefix came back: no progress.
                    empty_streak += 1;
                    match download_empty_decision(
                        offset, expected, hint, empty_streak) {
                        DownloadEmpty::Retry => {
                            tokio::time::sleep(
                                download_retry_delay(empty_streak)).await;
                            continue;
                        }
                        DownloadEmpty::Accept => break,
                        DownloadEmpty::Fail => {
                            return Err(format!(
                                "download_media: got 0 bytes, expected {}",
                                expected.unwrap_or(0)));
                        }
                    }
                }
                let start = skip as usize;
                file.write_all(&part.bytes[start..start + write_len])
                    .await
                    .map_err(|e| format!(
                        "download_media: write {}: {e}",
                        path.to_string_lossy()))?;
                // Advance by the bytes actually received, never
                // by the requested limit; a short chunk simply
                // means the next request resumes here.
                offset += write_len as u64;
                empty_streak = 0;
                error_streak = 0;
            }
            Ok(grammers_tl_types::enums::upload::File::CdnRedirect(
                redirect,
            )) => {
                // cdn_supported=false: the master DC must serve
                // the file itself. Retry the same offset a few
                // times, then fail loudly — grammers panicked
                // here, and silently stopping would truncate.
                error_streak += 1;
                if error_streak > DOWNLOAD_ERROR_RETRIES {
                    return Err(format!(
                        "download_media: CDN redirect to DC {} despite \
                         cdn_supported=false at offset {offset}",
                        redirect.dc_id));
                }
                tokio::time::sleep(download_retry_delay(error_streak)).await;
            }
            Err(error) => {
                if let grammers_client::InvocationError::Rpc(rpc) = &error {
                    if rpc.code == 303 {
                        if let Some(target) = rpc.value {
                            migrate_hops += 1;
                            if migrate_hops > DOWNLOAD_ERROR_RETRIES {
                                return Err(format!(
                                    "download_media: {error} \
                                     (at offset {offset})"));
                            }
                            dc_id = Some(target as i32);
                            continue;
                        }
                    }
                    if rpc.name == "AUTH_KEY_UNREGISTERED" {
                        if let Some(target) =
                            dc_id.filter(|dc| auth_copied_to != Some(*dc))
                        {
                            download_copy_auth(client, target).await?;
                            auth_copied_to = Some(target);
                            continue;
                        }
                    }
                    if rpc.name.contains("FLOOD") {
                        if let Some(wait) =
                            rpc.value.filter(|wait| *wait <= 30)
                        {
                            error_streak += 1;
                            if error_streak <= DOWNLOAD_ERROR_RETRIES {
                                tokio::time::sleep(
                                    Duration::from_secs(wait as u64 + 1))
                                    .await;
                                continue;
                            }
                        }
                    }
                }
                if download_error_is_transient(&error)
                    && error_streak < DOWNLOAD_ERROR_RETRIES
                {
                    error_streak += 1;
                    tokio::time::sleep(
                        download_retry_delay(error_streak)).await;
                    continue;
                }
                return Err(match expected {
                    Some(expected) => format!(
                        "download_media: {error} \
                         (got {offset} bytes, expected {expected})"),
                    None => format!(
                        "download_media: {error} (at offset {offset})"),
                });
            }
        }
    }
    file.flush()
        .await
        .map_err(|e| format!("download_media: write {}: {e}",
            path.to_string_lossy()))?;
    Ok(offset)
}

/// Message-media download for callers that used
/// Message::download_media: Ok(false) when there is no media.
/// Only a document's size is trusted as `expected`.
pub(crate) async fn download_message_media_resilient(
    client: &Client,
    msg: &Message,
    path: &std::path::Path,
) -> Result<bool, String> {
    let Some(media) = msg.media() else {
        return Ok(false);
    };
    let expected = match &media {
        grammers_client::media::Media::Document(doc) => {
            doc.size().filter(|size| *size > 0).map(|size| size as u64)
        }
        grammers_client::media::Media::Sticker(sticker) => {
            sticker.document.size()
                .filter(|size| *size > 0).map(|size| size as u64)
        }
        _ => None,
    };
    download_media_resilient(client, &media, path, expected).await?;
    Ok(true)
}



#[cfg(test)]
mod download_media_tests {
    use super::*;

    #[test]
    fn chunk_plan_full_and_remaining() {
        // Start of a big file: one 512 KiB precise part.
        assert_eq!(download_chunk_plan(0, Some(5_000_000)),
            Some((0, 512 * 1024, 0)));
        // Tail smaller than a chunk: limit rounds up to 1 KiB.
        assert_eq!(download_chunk_plan(1_000_000, Some(1_000_500)),
            Some((999_424, 2048, 576)));
        // Reached the known size: no more requests.
        assert_eq!(download_chunk_plan(100, Some(100)), None);
        assert_eq!(download_chunk_plan(0, Some(0)), None);
        // Unknown size still plans a full chunk.
        assert_eq!(download_chunk_plan(0, None),
            Some((0, 512 * 1024, 0)));
    }

    #[test]
    fn chunk_plan_stays_in_window_and_realigns() {
        // 512 KiB into a 1 MiB window: only the window tail fits.
        let (offset, limit, skip) =
            download_chunk_plan(768 * 1024, None).unwrap();
        assert_eq!((offset, limit, skip), (768 * 1024, 256 * 1024, 0));
        // A short chunk left the offset unaligned: re-fetch from
        // the 1 KiB floor and skip the prefix already on disk.
        let (offset, limit, skip) =
            download_chunk_plan(100_000, Some(900_000)).unwrap();
        assert_eq!(offset, 99_328);
        assert_eq!(skip, 672);
        assert_eq!(limit % 1024, 0);
        assert!(offset / (1024 * 1024)
            == (offset + limit as i64 - 1) / (1024 * 1024));
    }

    #[test]
    fn short_chunk_advances_by_actual_bytes_not_limit() {
        // The grammers bug: a 128 KiB reply to a 512 KiB request
        // was EOF. Here all of it is accepted and the next plan
        // resumes exactly at 128 KiB, still short of expected.
        let accepted = download_accept_len(
            0, Some(2_000_000), 0, 128 * 1024);
        assert_eq!(accepted, 128 * 1024);
        assert_eq!(download_chunk_plan(accepted as u64, Some(2_000_000)),
            Some((128 * 1024, 512 * 1024, 0)));
        // A reply longer than the metadata is truncated to it.
        assert_eq!(download_accept_len(90, Some(100), 0, 512), 10);
        // Only the re-fetched aligned prefix: no progress.
        assert_eq!(download_accept_len(100_000, None, 672, 672), 0);
        assert_eq!(download_accept_len(100_000, None, 672, 100), 0);
    }

    #[test]
    fn empty_reply_retries_then_accepts_smaller_whole_file() {
        // First empty replies at the same offset are retried:
        // a truncated stream is not EOF yet.
        assert_eq!(download_empty_decision(500, Some(1000), None, 1),
            DownloadEmpty::Retry);
        assert_eq!(download_empty_decision(500, Some(1000), None, 2),
            DownloadEmpty::Retry);
        // Persistently empty after some bytes: the server's file
        // is whole but smaller than the metadata — accept it
        // instead of failing got != expected.
        assert_eq!(download_empty_decision(500, Some(1000), None, 3),
            DownloadEmpty::Accept);
        assert_eq!(download_empty_decision(500, None, None, 3),
            DownloadEmpty::Accept);
        // Nothing at all for a known non-zero file still fails;
        // an unknown-size empty file is a plain 0-byte result.
        assert_eq!(download_empty_decision(0, Some(1000), None, 3),
            DownloadEmpty::Fail);
        assert_eq!(download_empty_decision(0, None, None, 3),
            DownloadEmpty::Accept);
        // Ordinary EOF at/past the size hint is believed at
        // once; below the hint an empty reply is retried.
        assert_eq!(download_empty_decision(1000, None, Some(1000), 1),
            DownloadEmpty::Accept);
        assert_eq!(download_empty_decision(500, None, Some(1000), 1),
            DownloadEmpty::Retry);
        assert_eq!(download_empty_decision(500, None, Some(1000), 3),
            DownloadEmpty::Accept);
    }

    #[test]
    fn simulated_short_chunk_server_downloads_whole_file() {
        // Server holds 900_001 bytes (metadata claims more) and
        // never returns more than 100_000 bytes per request,
        // whatever the limit — the old code stopped at the first
        // short chunk. Drive plan/accept/empty like the loop.
        let server_len = 900_001u64;
        let expected = Some(1_200_000u64);
        let mut offset = 0u64;
        let mut empty_streak = 0u32;
        let mut requests = 0u32;
        loop {
            let Some((request_offset, limit, skip)) =
                download_chunk_plan(offset, expected)
            else { break };
            requests += 1;
            assert!(requests < 100, "download loop did not converge");
            let available = server_len
                .saturating_sub(request_offset as u64)
                .min(limit as u64)
                .min(100_000) as usize;
            let accepted = download_accept_len(
                offset, expected, skip, available);
            if accepted == 0 {
                empty_streak += 1;
                match download_empty_decision(
                    offset, expected, None, empty_streak) {
                    DownloadEmpty::Retry => continue,
                    DownloadEmpty::Accept => break,
                    DownloadEmpty::Fail => panic!("unexpected Fail"),
                }
            }
            offset += accepted as u64;
            empty_streak = 0;
        }
        assert_eq!(offset, server_len);
    }
}

// ---------------------------------------------------------------------------
// Rich payloads (sidecar rich dict) -> TL InputRichMessage with files.
// ---------------------------------------------------------------------------

async fn build_rich(
    client: &Client,
    ctx: &ActionCtx,
    action: &Json,
    buttons: &[Vec<pymodules::PyButton>],
) -> Result<(grammers_tl_types::enums::InputRichMessage, String), String> {
    let rich = action.get("rich").cloned().unwrap_or(Json::Null);
    let mut files = Vec::new();
    if let Some(list) = rich.get("files").and_then(Json::as_array) {
        for entry in list {
            let id = payload_str(entry, "ref")
                .or_else(|| payload_str(entry, "id"))
                .unwrap_or("file")
                .to_string();
            let kind = inline::RichMediaKind::infer(
                payload_str(entry, "file_path").unwrap_or(""),
                payload_str(entry, "media_kind").and_then(inline::RichMediaKind::parse),
            );
            let file = if let Some(reference) = entry.get("media_ref").filter(|r| !r.is_null()) {
                let doc_id = reference.get("id").and_then(Json::as_i64).unwrap_or(0);
                let access_hash = reference.get("access_hash").and_then(Json::as_i64).unwrap_or(0);
                let file_reference = reference.get("file_reference")
                    .map(file_reference_bytes).unwrap_or_default();
                if reference.get("kind").and_then(Json::as_str) == Some("photo") {
                    inline::RichFile {
                        id: id.clone(),
                        kind: inline::RichFileKind::Photo(grammers_tl_types::enums::InputPhoto::Photo(
                            grammers_tl_types::types::InputPhoto { id: doc_id, access_hash, file_reference },
                        )),
                    }
                } else {
                    inline::RichFile {
                        id: id.clone(),
                        kind: inline::RichFileKind::Document(grammers_tl_types::enums::InputDocument::Document(
                            grammers_tl_types::types::InputDocument { id: doc_id, access_hash, file_reference },
                        )),
                    }
                }
            } else if let Some(b64) = payload_str(entry, "file_b64") {
                api_gate("UploadFile")?;
                inline::upload_rich_file_bytes(
                    client, &id,
                    payload_str(entry, "file_name").unwrap_or("file.bin"),
                    b64_decode(b64)?, kind,
                ).await.map_err(|e| e.to_string())?
            } else if let Some(url) = payload_str(entry, "file_url") {
                api_gate("UploadFile")?;
                inline::upload_rich_file_url(client, &id, url, Some(kind)).await
                    .map_err(|e| e.to_string())?
            } else {
                let path = materialize_file(entry).await?;
                api_gate("UploadFile")?;
                inline::upload_rich_file(client, &id, &path, Some(kind)).await
                    .map_err(|e| e.to_string())?
            };
            files.push(file);
        }
    }
    let options = inline::RichOptions {
        rtl: rich.get("rtl").and_then(Json::as_bool).unwrap_or(false),
        noautolink: rich.get("noautolink").and_then(Json::as_bool).unwrap_or(false),
    };
    let mut html = payload_str(&rich, "rich_html").map(str::to_string);
    if html.is_none() {
        if let Some(message) = rich.get("rich_message") {
            html = message.as_str().map(str::to_string)
                .or_else(|| payload_str(message, "html").map(str::to_string))
                .or_else(|| payload_str(message, "rich_html").map(str::to_string));
        }
    }
    if let Some(html_text) = &mut html {
        // Auto-patch module rich HTML: unescape safe fragments,
        // premium emoji -> plain fallback without Premium.
        *html_text = inline::patch_module_rich_html(
            html_text,
            OWNER_PREMIUM.load(std::sync::atomic::Ordering::Relaxed),
        );
        if !buttons.is_empty() && !html_text.contains("tg-button") {
            *html_text = py_html_with_buttons(html_text, buttons);
        }
    }
    if html.is_none() {
        // Prebuilt rich_message blocks (man banner style): the shim
        // renders them to rich HTML in `rich_blocks_html`.
        html = payload_str(&rich, "rich_blocks_html").map(str::to_string)
            .filter(|h| !h.trim().is_empty());
    }
    let markdown = payload_str(&rich, "rich_markdown").map(str::to_string)
        .or_else(|| rich.get("rich_message")
            .and_then(|m| payload_str(m, "markdown").map(str::to_string)));
    let fallback = html.as_deref()
        .map(|h| grammers_client::parsers::parse_html_message(&preprocess_premium_html(h)).0)
        .or_else(|| markdown.clone())
        .unwrap_or_default();
    let built = inline::build_input_rich_message(
        html.as_deref(), markdown.as_deref(), None, &files, options,
    ).map_err(|e| e.to_string())?;
    let _ = ctx;
    Ok((built, fallback))
}

/// Edit an inline-bot message rich, issued by the MTProto bot client
/// (original `_inline_client`: the user account gets
/// BOT_METHOD_INVALID). Falls back to the user client only when the
/// bot client is not running; the error is returned, never swallowed,
/// so callers log the real reason before any plain fallback.
async fn edit_inline_rich(
    user_client: &Client,
    inline_id: &str,
    rich: grammers_tl_types::enums::InputRichMessage,
    fallback: &str,
    markup: Option<grammers_tl_types::enums::ReplyMarkup>,
) -> Result<(), String> {
    let parsed = inline::InlineMessageId::parse(inline_id)
        .ok_or_else(|| format!("bad inline_message_id {inline_id:?}"))?;
    let client = inline::mtproto_bot_client()
        .unwrap_or_else(|| user_client.clone());
    api_gate("EditInlineBotMessage")?;
    inline::mtproto_edit_inline_rich_message(
        &client, &parsed, rich, fallback, markup,
    )
    .await
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn admin_rights_json(rights: &grammers_tl_types::types::ChatAdminRights) -> Json {
    json!({
        "change_info": rights.change_info,
        "post_messages": rights.post_messages,
        "edit_messages": rights.edit_messages,
        "delete_messages": rights.delete_messages,
        "ban_users": rights.ban_users,
        "invite_users": rights.invite_users,
        "pin_messages": rights.pin_messages,
        "add_admins": rights.add_admins,
        "anonymous": rights.anonymous,
        "manage_call": rights.manage_call,
        "other": rights.other,
        "manage_topics": rights.manage_topics,
        "post_stories": rights.post_stories,
        "edit_stories": rights.edit_stories,
        "delete_stories": rights.delete_stories,
        "manage_direct_messages": rights.manage_direct_messages,
        "manage_ranks": rights.manage_ranks,
        "manage_linked_peers": rights.manage_linked_peers,
        "manage_welcome_messages": rights.manage_welcome_messages,
    })
}

fn banned_rights_json(rights: &grammers_tl_types::types::ChatBannedRights) -> Json {
    json!({
        "until_date": rights.until_date,
        "view_messages": rights.view_messages,
        "send_messages": rights.send_messages,
        "send_media": rights.send_media,
        "send_stickers": rights.send_stickers,
        "send_gifs": rights.send_gifs,
        "send_games": rights.send_games,
        "send_inline": rights.send_inline,
        "embed_links": rights.embed_links,
        "send_polls": rights.send_polls,
        "change_info": rights.change_info,
        "invite_users": rights.invite_users,
        "pin_messages": rights.pin_messages,
        "manage_topics": rights.manage_topics,
        "send_photos": rights.send_photos,
        "send_videos": rights.send_videos,
        "send_roundvideos": rights.send_roundvideos,
        "send_audios": rights.send_audios,
        "send_voices": rights.send_voices,
        "send_docs": rights.send_docs,
        "send_plain": rights.send_plain,
        "edit_rank": rights.edit_rank,
        "send_reactions": rights.send_reactions,
        "manage_linked_peers": rights.manage_linked_peers,
    })
}

async fn user_peer_ref(
    client: &Client,
    ctx: &ActionCtx,
    action: &Json,
) -> Result<PeerRef, String> {
    if let Some(user) = action.get("user").filter(|u| u.is_object()) {
        return resolve_peer_ref(client, &ctx.session, user).await;
    }
    if let Some(user_id) = action.get("user_id").and_then(Json::as_i64) {
        return resolve_peer_ref(client, &ctx.session, &json!({"chat_id": user_id})).await;
    }
    Err("action: no user/user_id".into())
}

fn spec_with_buttons(action: &Json, premium: bool) -> MsgSpec {
    let buttons = action_buttons(action);
    if buttons.is_empty() {
        return spec_from_json(action, premium, None);
    }
    let html = action.get("html").and_then(Json::as_str).unwrap_or_default();
    let with_buttons = py_html_with_buttons(html, &buttons);
    spec_from_json(action, premium, Some(&with_buttons))
}


/// messages.Messages -> (message dicts, server total). Slice and
/// ChannelMessages carry the real count Telethon exposes as
/// TotalList.total; the plain variant is the whole result.
fn messages_page(
    result: grammers_tl_types::enums::messages::Messages,
) -> (Vec<Json>, i64) {
    use grammers_tl_types::enums::messages::Messages as M;
    match result {
        M::Messages(t) => {
            let total = t.messages.len() as i64;
            (t.messages.iter().map(raw_message_json).collect(), total)
        }
        M::Slice(t) => (
            t.messages.iter().map(raw_message_json).collect(),
            t.count as i64,
        ),
        M::ChannelMessages(t) => (
            t.messages.iter().map(raw_message_json).collect(),
            t.count as i64,
        ),
        M::NotModified(t) => (Vec::new(), t.count as i64),
    }
}

/// Sidecar filter name (InputMessagesFilter* minus the prefix, or a
/// plain alias) -> TL constructor. Unknown names are an error, not
/// a silent empty filter.
fn messages_filter(
    name: Option<&str>,
) -> Result<Option<grammers_tl_types::enums::MessagesFilter>, String> {
    use grammers_tl_types::enums::MessagesFilter as F;
    let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    let key = name
        .strip_prefix("InputMessagesFilter")
        .unwrap_or(name)
        .to_lowercase()
        .replace(['_', '-', ' '], "");
    Ok(Some(match key.as_str() {
        "empty" | "none" => return Ok(None),
        "photos" | "photo" => F::InputMessagesFilterPhotos,
        "video" | "videos" => F::InputMessagesFilterVideo,
        "photovideo" | "photosvideos" | "photovideos" => {
            F::InputMessagesFilterPhotoVideo
        }
        "document" | "documents" | "file" | "files" => {
            F::InputMessagesFilterDocument
        }
        "url" | "urls" | "link" | "links" => F::InputMessagesFilterUrl,
        "gif" | "gifs" => F::InputMessagesFilterGif,
        "voice" | "voices" => F::InputMessagesFilterVoice,
        "music" | "audio" | "audios" => F::InputMessagesFilterMusic,
        "chatphotos" | "chatphoto" => F::InputMessagesFilterChatPhotos,
        "phonecalls" | "phonecall" | "calls" => {
            F::InputMessagesFilterPhoneCalls(
                grammers_tl_types::types::InputMessagesFilterPhoneCalls {
                    missed: false,
                },
            )
        }
        "roundvoice" => F::InputMessagesFilterRoundVoice,
        "roundvideo" | "videonote" | "videonotes" => {
            F::InputMessagesFilterRoundVideo
        }
        "mymentions" | "mentions" => F::InputMessagesFilterMyMentions,
        "geo" | "location" => F::InputMessagesFilterGeo,
        "contacts" | "contact" => F::InputMessagesFilterContacts,
        "pinned" => F::InputMessagesFilterPinned,
        "poll" | "polls" => F::InputMessagesFilterPoll,
        _ => return Err(format!("unknown messages filter: {name}")),
    }))
}

/// A media_ref dict (sidecar _Media.to_dict / registry stub) as a
/// downloadable: sticker/gift/story/music/profile-photo documents
/// and photos download by InputFileLocation, no message needed.
struct RefDownloadable {
    location: grammers_tl_types::enums::InputFileLocation,
    size: Option<usize>,
    dc_id: Option<i32>,
}

impl grammers_client::media::Downloadable for RefDownloadable {
    fn to_raw_input_location(
        &self,
    ) -> Option<grammers_tl_types::enums::InputFileLocation> {
        Some(self.location.clone())
    }
    fn size(&self) -> Option<usize> {
        self.size
    }
    fn dc_id(&self) -> Option<i32> {
        self.dc_id
    }
}

fn media_ref_downloadable(
    action: &Json,
) -> Option<Result<RefDownloadable, String>> {
    let media_ref = action.get("media_ref")?.as_object()?;
    // Nested wrappers: {"document": {...}} / {"photo": {...}}.
    let inner = ["document", "photo", "sticker", "music", "video"]
        .iter()
        .find_map(|k| media_ref.get(*k).and_then(Json::as_object)
            .filter(|o| o.get("id").and_then(Json::as_i64)
                .is_some_and(|id| id != 0)));
    let media_ref = inner.unwrap_or(media_ref);
    let id = media_ref.get("id").and_then(Json::as_i64)
        .filter(|id| *id != 0)?;
    let access_hash = media_ref.get("access_hash")
        .and_then(Json::as_i64).unwrap_or(0);
    let file_reference = match media_ref.get("file_reference") {
        Some(Json::String(text)) if !text.is_empty() => {
            match b64_decode(text) {
                Ok(bytes) => bytes,
                Err(e) => return Some(Err(format!(
                    "download_media: bad file_reference: {e}"))),
            }
        }
        Some(Json::Array(bytes)) => bytes.iter()
            .filter_map(Json::as_u64).map(|b| b as u8).collect(),
        _ => Vec::new(),
    };
    let kind = media_ref.get("kind").and_then(Json::as_str)
        .or_else(|| action.get("media_kind").and_then(Json::as_str))
        .unwrap_or("document");
    let size = media_ref.get("size").and_then(Json::as_i64)
        .filter(|v| *v > 0).map(|v| v as usize);
    let dc_id = media_ref.get("dc_id").and_then(Json::as_i64)
        .filter(|v| *v != 0).map(|v| v as i32);
    let thumb = action.get("thumb").cloned().unwrap_or(Json::Null);
    let location = if kind == "photo" {
        // Largest size by default; thumb=<index|type> picks one.
        let sizes = media_ref.get("sizes").and_then(Json::as_array)
            .or_else(|| media_ref.get("thumbs").and_then(Json::as_array));
        let thumb_size = match (&thumb, sizes) {
            (Json::String(name), _) if !name.is_empty() => name.clone(),
            (Json::Number(n), Some(list)) => list
                .get(n.as_u64().unwrap_or(0) as usize)
                .and_then(|v| v.get("type")).and_then(Json::as_str)
                .unwrap_or("w").to_string(),
            (_, Some(list)) => list.iter()
                .max_by_key(|v| v.get("size").and_then(Json::as_i64)
                    .unwrap_or(0))
                .and_then(|v| v.get("type")).and_then(Json::as_str)
                .unwrap_or("w").to_string(),
            _ => "w".to_string(),
        };
        grammers_tl_types::types::InputPhotoFileLocation {
            id,
            access_hash,
            file_reference,
            thumb_size,
        }.into()
    } else {
        let thumb_size = match &thumb {
            Json::String(name) => name.clone(),
            Json::Number(n) => media_ref.get("thumbs")
                .and_then(Json::as_array)
                .and_then(|list| list.get(n.as_u64().unwrap_or(0) as usize))
                .and_then(|v| v.get("type")).and_then(Json::as_str)
                .unwrap_or_default().to_string(),
            Json::Bool(true) => media_ref.get("thumbs")
                .and_then(Json::as_array)
                .and_then(|list| list.iter().max_by_key(|v| {
                    v.get("size").and_then(Json::as_i64).unwrap_or(0)
                }))
                .and_then(|v| v.get("type")).and_then(Json::as_str)
                .unwrap_or_default().to_string(),
            _ => String::new(),
        };
        grammers_tl_types::types::InputDocumentFileLocation {
            id,
            access_hash,
            file_reference,
            thumb_size,
        }.into()
    };
    Some(Ok(RefDownloadable { location, size, dc_id }))
}

async fn execute_py_action(
    client: Client,
    ctx: Arc<ActionCtx>,
    action: Json,
) -> Result<Json, String> {
    use grammers_tl_types::functions as f;
    let session = &ctx.session;
    let kind = action.get("kind").and_then(Json::as_str).unwrap_or_default().to_string();
    let err = |e: grammers_client::InvocationError| e.to_string();
    let peer = |action: &Json| {
        let client = client.clone();
        let session = Arc::clone(session);
        let action = action.clone();
        async move { resolve_peer_ref(&client, &session, &action).await }
    };
    match kind.as_str() {
        "get_me" => {
            // Cached at boot: every module on_load calling get_me
            // used to cost a network roundtrip inside Modules time.
            if let Some(me) = ctx.me_json.lock().await.clone() {
                return Ok(me);
            }
            api_gate("GetUsers")?;
            let me = client.get_me().await.map_err(err)?;
            let value = entity_json_peer(&Peer::User(me));
            *ctx.me_json.lock().await = Some(value.clone());
            Ok(value)
        }
        "get_entity" => {
            let peer_ref = peer(&action).await?;
            api_gate("GetUsers")?;
            let resolved = client.resolve_peer(peer_ref).await.map_err(err)?;
            Ok(entity_json_peer(&resolved))
        }
        "send_message" => {
            let peer_ref = peer(&action).await?;
            let spec = spec_with_buttons(&action, ctx.premium());
            let media = if has_media_payload(&action) {
                Some(build_input_media(&client, &ctx, &media_payload_of(&action)).await?)
            } else {
                None
            };
            send_spec(&client, &ctx, peer_ref, &spec, media, None).await
        }
        "edit_message" => {
            let peer_ref = peer(&action).await?;
            let message_id = action.get("message_id").and_then(Json::as_i64).unwrap_or(0) as i32;
            let buttons = action_buttons(&action);
            let buttons_set = action.get("buttons_set").and_then(Json::as_bool).unwrap_or(false);
            let spec = spec_with_buttons(&action, ctx.premium());
            let media = if has_media_payload(&action) {
                Some(build_input_media(&client, &ctx, &media_payload_of(&action)).await?)
            } else {
                None
            };
            // buttons=[] explicitly set: strip the inline keyboard.
            let remove_buttons = buttons_set && buttons.is_empty();
            if media.is_none() && !remove_buttons && !spec.needs_raw_send() {
                api_gate("EditMessage")?;
                client.edit_message(peer_ref, message_id, spec.input_message())
                    .await.map_err(err)?;
                let fetched = client.get_messages_by_id(peer_ref, &[message_id]).await
                    .unwrap_or_default();
                return Ok(match fetched.into_iter().flatten().next() {
                    Some(msg) => message_json(&msg),
                    None => json!({"id": message_id, "text": spec.text, "raw_text": spec.text}),
                });
            }
            raw_edit(&client, peer_ref, message_id, &spec, media, None, remove_buttons).await
        }
        "send_rich_message" => {
            let peer_ref = peer(&action).await?;
            let buttons = action_buttons(&action);
            let spec = spec_from_json(&action, ctx.premium(), None);
            match build_rich(&client, &ctx, &action, &buttons).await {
                Ok((rich, _fallback)) => {
                    match raw_send(&client, &ctx, peer_ref, &spec, None, Some(rich)).await {
                        Ok(sent) => Ok(sent),
                        Err(e) if e.contains("RICH_MESSAGE_UNSUPPORTED")
                            && action.get("rich").and_then(|r| r.get("fallback"))
                                .and_then(Json::as_bool) != Some(false) =>
                        {
                            let spec = spec_with_buttons(&action, ctx.premium());
                            send_spec(&client, &ctx, peer_ref, &spec, None, None).await
                        }
                        Err(e) => Err(e),
                    }
                }
                Err(e) => Err(e),
            }
        }
        "edit_rich_message" => {
            let buttons = action_buttons(&action);
            // Buttons travel as reply_markup below, not tg-button rows.
            let (rich, fallback) = build_rich(&client, &ctx, &action, &[]).await?;
            let markup = if action.get("buttons_set").and_then(Json::as_bool).unwrap_or(false)
                && buttons.is_empty()
            {
                Some(grammers_tl_types::enums::ReplyMarkup::ReplyInlineMarkup(
                    grammers_tl_types::types::ReplyInlineMarkup { force_reply: false, rows: Vec::new() },
                ))
            } else {
                py_keyboard(&buttons).to_reply_markup()
            };
            if let Some(inline_id) = payload_str(&action, "inline_message_id") {
                edit_inline_rich(&client, inline_id, rich, &fallback, markup).await?;
                return Ok(json!(true));
            }
            let peer_ref = peer(&action).await?;
            let message_id = action.get("message_id").and_then(Json::as_i64).unwrap_or(0) as i32;
            let peer_input: grammers_tl_types::enums::InputPeer = peer_ref.into();
            api_gate("EditMessage")?;
            match inline::mtproto_edit_rich_message(
                &client, peer_input, message_id, rich, &fallback, markup,
            ).await {
                Ok(_) => Ok(json!({"id": message_id})),
                Err(e) if e.to_string().contains("RICH_MESSAGE_UNSUPPORTED") => {
                    let spec = spec_with_buttons(&action, ctx.premium());
                    raw_edit(&client, peer_ref, message_id, &spec, None, None, false).await
                }
                Err(e) => Err(e.to_string()),
            }
        }
        "get_rich_message" => {
            let peer_ref = peer(&action).await?;
            let message_id = action.get("message_id").and_then(Json::as_i64).unwrap_or(0) as i32;
            let peer_input: grammers_tl_types::enums::InputPeer = peer_ref.into();
            api_gate("GetMessages")?;
            let result = inline::mtproto_get_rich_message(&client, peer_input, message_id)
                .await.map_err(|e| e.to_string())?;
            let messages = match &result {
                grammers_tl_types::enums::messages::Messages::Messages(t) => &t.messages,
                grammers_tl_types::enums::messages::Messages::Slice(t) => &t.messages,
                grammers_tl_types::enums::messages::Messages::ChannelMessages(t) => &t.messages,
                grammers_tl_types::enums::messages::Messages::NotModified(_) => &[][..],
            };
            let first = messages.iter().find_map(|m| match m {
                grammers_tl_types::enums::Message::Message(t) => Some(t),
                _ => None,
            });
            Ok(json!({
                "id": message_id,
                "rich_message": first.map(|t| t.rich_message.is_some()).unwrap_or(false),
                "text": first.map(|t| t.message.clone()).unwrap_or_default(),
                "raw_text": first.map(|t| t.message.clone()).unwrap_or_default(),
                "entities": first.and_then(|t| t.entities.as_ref())
                    .map(|list| list.iter().map(entity_json).collect::<Vec<_>>())
                    .unwrap_or_default(),
            }))
        }
        "delete_messages" => {
            let peer_ref = peer(&action).await?;
            let ids: Vec<i32> = action.get("message_ids").and_then(Json::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_i64().map(|i| i as i32)).collect())
                .unwrap_or_default();
            let revoke = action.get("revoke").and_then(Json::as_bool).unwrap_or(true);
            api_gate("DeleteMessages")?;
            if peer_ref.id.kind() == PeerKind::Channel {
                let channel: grammers_tl_types::enums::InputChannel = peer_ref.into();
                for chunk in ids.chunks(100) {
                    client.invoke(&f::channels::DeleteMessages {
                        channel: channel.clone(),
                        id: chunk.to_vec(),
                    }).await.map_err(err)?;
                }
            } else {
                for chunk in ids.chunks(100) {
                    client.invoke(&f::messages::DeleteMessages {
                        revoke,
                        id: chunk.to_vec(),
                    }).await.map_err(err)?;
                }
            }
            Ok(json!(true))
        }
        "delete_dialog" => {
            let peer_ref = peer(&action).await?;
            api_gate("DeleteHistory")?;
            client.delete_dialog(peer_ref).await.map_err(err)?;
            Ok(json!(true))
        }
        "pin_message" | "unpin_message" => {
            let peer_ref = peer(&action).await?;
            let message_id = action.get("message_id").and_then(Json::as_i64).unwrap_or(0) as i32;
            let notify = action.get("notify").and_then(Json::as_bool).unwrap_or(true);
            let pm_oneside = action.get("pm_oneside").and_then(Json::as_bool).unwrap_or(false);
            let peer_input: grammers_tl_types::enums::InputPeer = peer_ref.into();
            api_gate("UpdatePinnedMessage")?;
            client.invoke(&f::messages::UpdatePinnedMessage {
                silent: !notify,
                unpin: kind == "unpin_message",
                pm_oneside,
                peer: peer_input,
                id: message_id,
            }).await.map_err(err)?;
            Ok(json!(true))
        }
        "unpin_all_messages" => {
            let peer_ref = peer(&action).await?;
            api_gate("UnpinAllMessages")?;
            client.unpin_all_messages(peer_ref).await.map_err(err)?;
            Ok(json!(true))
        }
        "forward_messages" => {
            let to_ref = peer(&action).await?;
            let from_action = if let Some(username) = payload_str(&action, "from_username") {
                json!({"username": username})
            } else {
                json!({"chat_id": action.get("from_chat_id").and_then(Json::as_i64).unwrap_or(0)})
            };
            let from_ref = resolve_peer_ref(&client, session, &from_action).await?;
            let ids: Vec<i32> = action.get("message_ids").and_then(Json::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_i64().map(|i| i as i32)).collect())
                .unwrap_or_default();
            let chat_id = to_ref.id.bot_api_dialog_id().unwrap_or(0);
            let comment_to = action.get("comment_to").and_then(Json::as_i64).map(|i| i as i32);
            api_gate("ForwardMessages")?;
            let updates = client.invoke(&f::messages::ForwardMessages {
                silent: payload_bool(&action, "silent"),
                background: payload_bool(&action, "background"),
                with_my_score: false,
                drop_author: payload_bool(&action, "drop_author"),
                drop_media_captions: payload_bool(&action, "drop_media_captions"),
                noforwards: payload_bool(&action, "noforwards"),
                allow_paid_floodskip: false,
                from_ephemeral: false,
                from_peer: from_ref.into(),
                id: ids.clone(),
                random_id: ids.iter().map(|_| random_id()).collect(),
                to_peer: to_ref.into(),
                top_msg_id: None,
                reply_to: comment_to.map(|msg_id| ReplySpec {
                    msg_id: Some(msg_id), ..Default::default()
                }).and_then(|r| r.to_tl()),
                schedule_date: action.get("schedule").and_then(Json::as_i64)
                    .filter(|s| *s > 0).map(|s| s as i32),
                schedule_repeat_period: None,
                send_as: None,
                quick_reply_shortcut: None,
                effect: None,
                video_timestamp: None,
                allow_paid_stars: None,
                suggested_post: None,
            }).await.map_err(err)?;
            Ok(json!({"messages": sent_messages_json(&updates, chat_id)}))
        }
        "send_file" => {
            let peer_ref = peer(&action).await?;
            let spec = spec_with_buttons(&action, ctx.premium());
            if payload_bool(&action, "album")
                || action.get("files").and_then(Json::as_array).map(|a| a.len() > 1).unwrap_or(false)
            {
                return send_album(&client, &ctx, peer_ref, &action, &spec).await;
            }
            let payload = media_payload_of(&action);
            let media = build_input_media(&client, &ctx, &payload).await?;
            send_spec(&client, &ctx, peer_ref, &spec, Some(media), None).await
        }
        "upload_file" => {
            let payload = media_payload_of(&action);
            let (uploaded, path, name, size) = upload_payload_file(&client, &payload).await?;
            let token = inline::random_hex(16);
            ctx.uploaded.lock().await.insert(token.clone(), UploadedHandle {
                uploaded,
                path: path.clone(),
                name: name.clone(),
                size,
            });
            Ok(json!({
                "uploaded": true,
                "uploaded_token": token,
                "token": token,
                "id": 0,
                "name": name,
                "file_name": name,
                "size": size,
                "path": path.to_string_lossy(),
            }))
        }
        "download_media" => {
            let want_bytes = payload_bool(&action, "want_bytes");
            let message_id = action.get("message_id").and_then(Json::as_i64).unwrap_or(0) as i32;
            // Direct media_ref (sticker/gift/story/music/photo with
            // no message, webpage/paid inner media): download by
            // InputFileLocation. Only when there is no usable
            // message reference, or the ref came from a wrapper.
            let has_message = message_id != 0
                && (action.get("chat_id").and_then(Json::as_i64)
                    .is_some_and(|id| id != 0)
                    || action.get("username").is_some());
            if let Some(downloadable) = media_ref_downloadable(&action)
                .filter(|_| !has_message
                    || payload_str(&action, "media_kind")
                        .is_some_and(|k| matches!(k,
                            "webpage" | "paid_media")))
            {
                let downloadable = downloadable?;
                let media_ref = action.get("media_ref")
                    .cloned().unwrap_or(Json::Null);
                let kind = media_ref.get("kind").and_then(Json::as_str)
                    .or_else(|| payload_str(&action, "media_kind"))
                    .unwrap_or("document");
                let default_name = payload_str(&action, "media_name")
                    .map(str::to_string)
                    .or_else(|| media_ref.get("file_name")
                        .and_then(Json::as_str).map(str::to_string))
                    .or_else(|| media_ref.get("name")
                        .and_then(Json::as_str).map(str::to_string))
                    .unwrap_or_else(|| {
                        let ext = match kind {
                            "photo" => "jpg",
                            "video" | "gif" => "mp4",
                            "voice" => "ogg",
                            "audio" | "music" => "mp3",
                            "sticker" => "webp",
                            _ => "bin",
                        };
                        format!("rcub_download_{}.{ext}",
                            media_ref.get("id")
                                .and_then(Json::as_i64).unwrap_or(0))
                    });
                let path = download_target(&action, &default_name);
                if let Some(parent) = path.parent() {
                    let _ = tokio::fs::create_dir_all(parent).await;
                }
                api_gate("GetFile")?;
                let expected = if action.get("thumb")
                    .is_none_or(|t| t.is_null()) && kind != "photo"
                {
                    downloadable.size
                        .filter(|size| *size > 0).map(|size| size as u64)
                } else {
                    None
                };
                download_media_resilient(
                    &client, &downloadable, &path, expected).await?;
                return finish_download(&path, want_bytes).await;
            }
            let peer_ref = peer(&action).await?;
            api_gate("GetMessages")?;
            let messages = client.get_messages_by_id(peer_ref, &[message_id]).await.map_err(err)?;
            let Some(Some(msg)) = messages.into_iter().next() else {
                return Ok(Json::Null);
            };
            let Some(media) = msg.media() else {
                return Ok(Json::Null);
            };
            let info = media_json(&media);
            let default_name = payload_str(&action, "media_name").map(str::to_string)
                .or_else(|| info.get("file_name").and_then(Json::as_str).map(str::to_string))
                .unwrap_or_else(|| {
                    let ext = match info.get("kind").and_then(Json::as_str).unwrap_or("") {
                        "photo" => "jpg",
                        "video" | "gif" => "mp4",
                        "voice" => "ogg",
                        "audio" => "mp3",
                        "sticker" => "webp",
                        _ => "bin",
                    };
                    format!("rcub_download_{message_id}.{ext}")
                });
            let path = download_target(&action, &default_name);
            if let Some(parent) = path.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            api_gate("GetFile")?;
            // thumb: index/true downloads a thumbnail size instead.
            let thumb = action.get("thumb").cloned().unwrap_or(Json::Null);
            let thumb_index = thumb.as_i64().map(|i| i as usize)
                .or_else(|| thumb.as_bool().filter(|b| *b).map(|_| usize::MAX));
            // Document size is the trusted expected size (the
            // downloader resumes short chunks by offset and only
            // accepts a smaller file on confirmed EOF, so a
            // truncated stream no longer surfaces as a bare
            // got != expected failure with no retry). Photo and
            // thumb sizes are approximate: no expected size.
            let expected = if thumb_index.is_none()
                && info.get("kind").and_then(Json::as_str) != Some("photo")
            {
                info.get("size").and_then(Json::as_i64)
                    .filter(|size| *size > 0).map(|size| size as u64)
            } else {
                None
            };
            let downloaded = match (thumb_index, &media) {
                (Some(index), grammers_client::media::Media::Photo(photo)) => {
                    let thumbs = photo.thumbs();
                    let size = if index == usize::MAX { thumbs.last() } else { thumbs.get(index) };
                    match size {
                        Some(size) => download_media_resilient(
                            &client, size, &path,
                            Some(size.size() as u64)).await.map(|_| ()),
                        None => Err("download_media: no such thumb".into()),
                    }
                }
                (Some(index), grammers_client::media::Media::Document(doc)) => {
                    let thumbs = doc.thumbs();
                    let size = if index == usize::MAX { thumbs.last() } else { thumbs.get(index) };
                    match size {
                        Some(size) => download_media_resilient(
                            &client, size, &path,
                            Some(size.size() as u64)).await.map(|_| ()),
                        None => Err("download_media: no such thumb".into()),
                    }
                }
                _ => download_media_resilient(
                    &client, &media, &path, expected).await.map(|_| ()),
            };
            downloaded?;
            finish_download(&path, want_bytes).await
        }
        "download_profile_photo" => {
            let want_bytes = payload_bool(&action, "want_bytes");
            let big = action.get("download_big").and_then(Json::as_bool)
                .or_else(|| action.get("big").and_then(Json::as_bool))
                .unwrap_or(false);
            let peer_ref = peer(&action).await?;
            api_gate("GetUsers")?;
            let resolved = client.resolve_peer(peer_ref).await.map_err(err)?;
            let Some(photo) = resolved.photo(big).await.map_err(err)? else {
                return Ok(Json::Null);
            };
            let path = download_target(&action, "rcub_profile_photo.jpg");
            if let Some(parent) = path.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            api_gate("GetFile")?;
            download_media_resilient(&client, &photo, &path, None).await?;
            finish_download(&path, want_bytes).await
        }
        "get_profile_photos" => {
            let peer_ref = peer(&action).await?;
            let limit = action.get("limit").and_then(Json::as_i64).unwrap_or(100).clamp(1, 1000) as usize;
            let offset = action.get("offset").and_then(Json::as_i64).unwrap_or(0).max(0) as usize;
            let max_id = action.get("max_id").and_then(Json::as_i64).unwrap_or(0);
            let user: grammers_tl_types::enums::InputUser = peer_ref.into();
            api_gate("GetUserPhotos")?;
            let result = client.invoke(&f::photos::GetUserPhotos {
                user_id: user,
                offset: offset as i32,
                max_id,
                limit: limit as i32,
            }).await.map_err(err)?;
            let (photos, total) = match result {
                grammers_tl_types::enums::photos::Photos::Photos(t) => (t.photos, None),
                grammers_tl_types::enums::photos::Photos::Slice(t) => (t.photos, Some(t.count)),
            };
            let list: Vec<Json> = photos.iter().map(|photo| {
                photo_json(&grammers_tl_types::types::MessageMediaPhoto {
                    spoiler: false,
                    live_photo: false,
                    photo: Some(photo.clone()),
                    ttl_seconds: None,
                    video: None,
                })
            }).collect();
            Ok(json!({"photos": list, "total": total.unwrap_or(list.len() as i32)}))
        }
        "get_permissions" => {
            let peer_ref = peer(&action).await?;
            let user_ref = user_peer_ref(&client, &ctx, &action).await?;
            api_gate("GetParticipant")?;
            // Raw channels.getParticipant for the detailed rights
            // grammers ParticipantPermissions does not expose.
            if peer_ref.id.kind() == PeerKind::Channel {
                let channel: grammers_tl_types::enums::InputChannel = peer_ref.into();
                let participant: grammers_tl_types::enums::InputPeer = user_ref.into();
                if let Ok(result) = client.invoke(&f::channels::GetParticipant {
                    channel,
                    participant,
                }).await {
                    let grammers_tl_types::enums::channels::ChannelParticipant::Participant(wrapper) = result;
                    use grammers_tl_types::enums::ChannelParticipant as CP;
                    let (kind, admin, banned, rank) = match &wrapper.participant {
                        CP::Creator(t) => ("creator",
                            match &t.admin_rights {
                                grammers_tl_types::enums::ChatAdminRights::Rights(r) => Some(admin_rights_json(r)),
                            }, None, t.rank.clone()),
                        CP::Admin(t) => ("admin",
                            match &t.admin_rights {
                                grammers_tl_types::enums::ChatAdminRights::Rights(r) => Some(admin_rights_json(r)),
                            }, None, t.rank.clone()),
                        CP::Banned(t) => ("banned", None,
                            match &t.banned_rights {
                                grammers_tl_types::enums::ChatBannedRights::Rights(r) => Some(banned_rights_json(r)),
                            }, t.rank.clone()),
                        CP::Left(_) => ("left", None, None, None),
                        _ => ("member", None, None, None),
                    };
                    return Ok(json!({
                        "is_creator": kind == "creator",
                        "is_admin": kind == "admin" || kind == "creator",
                        "is_banned": kind == "banned",
                        "has_left": kind == "left",
                        "participant": {
                            "type": kind,
                            "admin_rights": admin,
                            "banned_rights": banned,
                            "rank": rank,
                        },
                    }));
                }
            }
            let perms = client.get_permissions(peer_ref, user_ref).await.map_err(err)?;
            Ok(json!({
                "is_creator": perms.is_creator(),
                "is_admin": perms.is_admin(),
                "is_banned": perms.is_banned(),
                "has_left": perms.has_left(),
                "participant": {
                    "type": if perms.is_creator() { "creator" }
                        else if perms.is_admin() { "admin" }
                        else if perms.is_banned() { "banned" }
                        else { "member" },
                },
            }))
        }
        "edit_admin" => {
            let peer_ref = peer(&action).await?;
            let user_ref = user_peer_ref(&client, &ctx, &action).await?;
            let is_admin = action.get("is_admin").and_then(Json::as_bool).unwrap_or(true);
            let rights = action.get("admin_rights").cloned().unwrap_or(Json::Null);
            let get = |k: &str| is_admin && rights.get(k).and_then(Json::as_bool).unwrap_or(false);
            let channel: grammers_tl_types::enums::InputChannel = peer_ref.into();
            let user: grammers_tl_types::enums::InputUser = user_ref.into();
            api_gate("EditAdmin")?;
            client.invoke(&f::channels::EditAdmin {
                channel,
                user_id: user,
                admin_rights: grammers_tl_types::enums::ChatAdminRights::Rights(
                    grammers_tl_types::types::ChatAdminRights {
                        change_info: get("change_info"),
                        post_messages: get("post_messages"),
                        edit_messages: get("edit_messages"),
                        delete_messages: get("delete_messages"),
                        ban_users: get("ban_users"),
                        invite_users: get("invite_users"),
                        pin_messages: get("pin_messages"),
                        add_admins: get("add_admins"),
                        anonymous: get("anonymous"),
                        manage_call: get("manage_call"),
                        other: get("other"),
                        manage_topics: get("manage_topics"),
                        post_stories: get("post_stories"),
                        edit_stories: get("edit_stories"),
                        delete_stories: get("delete_stories"),
                        manage_direct_messages: get("manage_direct_messages"),
                        manage_linked_peers: get("manage_linked_peers"),
                        manage_ranks: get("manage_ranks"),
                        manage_welcome_messages: get("manage_welcome_messages"),
                    },
                ),
                rank: payload_str(&action, "rank")
                    .or_else(|| payload_str(&action, "title"))
                    .map(str::to_string),
            }).await.map_err(err)?;
            Ok(json!(true))
        }
        "edit_permissions" => {
            let peer_ref = peer(&action).await?;
            let user_ref = user_peer_ref(&client, &ctx, &action).await?;
            let banned = action.get("banned_rights").cloned().unwrap_or(Json::Null);
            let get = |k: &str| banned.get(k).and_then(Json::as_bool).unwrap_or(false);
            let until_date = action.get("until_date").and_then(Json::as_i64)
                .or_else(|| banned.get("until_date").and_then(Json::as_i64))
                .unwrap_or(0) as i32;
            let channel: grammers_tl_types::enums::InputChannel = peer_ref.into();
            let participant: grammers_tl_types::enums::InputPeer = user_ref.into();
            api_gate("EditBanned")?;
            client.invoke(&f::channels::EditBanned {
                channel,
                participant,
                banned_rights: grammers_tl_types::enums::ChatBannedRights::Rights(
                    grammers_tl_types::types::ChatBannedRights {
                        view_messages: get("view_messages"),
                        send_messages: get("send_messages"),
                        send_media: get("send_media"),
                        send_stickers: get("send_stickers"),
                        send_gifs: get("send_gifs"),
                        send_games: get("send_games"),
                        send_inline: get("send_inline"),
                        embed_links: get("embed_links"),
                        send_polls: get("send_polls"),
                        change_info: get("change_info"),
                        invite_users: get("invite_users"),
                        pin_messages: get("pin_messages"),
                        manage_topics: get("manage_topics"),
                        send_photos: get("send_photos"),
                        send_videos: get("send_videos"),
                        send_roundvideos: get("send_roundvideos"),
                        send_audios: get("send_audios"),
                        send_voices: get("send_voices"),
                        send_docs: get("send_docs"),
                        send_plain: get("send_plain"),
                        edit_rank: get("edit_rank"),
                        send_reactions: get("send_reactions"),
                        manage_linked_peers: get("manage_linked_peers"),
                        until_date,
                    },
                ),
            }).await.map_err(err)?;
            Ok(json!(true))
        }
        "kick_participant" => {
            let peer_ref = peer(&action).await?;
            let user_ref = user_peer_ref(&client, &ctx, &action).await?;
            api_gate("EditBanned")?;
            client.kick_participant(peer_ref, user_ref).await.map_err(err)?;
            Ok(json!(true))
        }
        "inline_query" => {
            let query = payload_str(&action, "query").unwrap_or_default().to_string();
            let bot_name = payload_str(&action, "bot").map(str::to_string);
            let bot_name = match bot_name {
                Some(name) => Some(name),
                None => ctx.bot_username.lock().await.clone(),
            };
            let Some(bot_name) = bot_name else {
                return Err("inline_query: no bot username".into());
            };
            let bot_ref = resolve_peer_ref(&client, session,
                &json!({"username": bot_name.trim_start_matches('@')})).await?;
            let peer_ref = if action.get("chat_id").is_some() || action.get("username").is_some() {
                peer(&action).await?
            } else {
                resolve_peer_ref(&client, session, &json!({"chat_id": ctx.owner_id()})).await?
            };
            api_gate("GetInlineBotResults")?;
            let mut iter = client.inline_query(bot_ref, &query).peer(peer_ref);
            let mut out = Vec::new();
            while out.len() < 50 {
                match iter.next().await.map_err(err)? {
                    Some(result) => {
                        let (result_type, title, description) = match &result.raw {
                            grammers_tl_types::enums::BotInlineResult::Result(t) =>
                                (t.r#type.clone(), t.title.clone(), t.description.clone()),
                            grammers_tl_types::enums::BotInlineResult::BotInlineMediaResult(t) =>
                                (t.r#type.clone(), t.title.clone(), t.description.clone()),
                        };
                        out.push(json!({
                            "id": result.id(),
                            "type": result_type,
                            "title": title,
                            "description": description,
                        }));
                    }
                    None => break,
                }
            }
            Ok(Json::Array(out))
        }
        "get_messages" => {
            let peer_ref = peer(&action).await?;
            let ids: Vec<i32> = action.get("message_ids").and_then(Json::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_i64().map(|i| i as i32)).collect())
                .unwrap_or_default();
            api_gate("GetMessages")?;
            let messages = client.get_messages_by_id(peer_ref, &ids).await.map_err(err)?;
            let list: Vec<Json> = messages.iter().flatten()
                .map(message_json).collect();
            Ok(json!({"messages": list, "total": list.len()}))
        }
        "iter_messages" => {
            // Telethon get_messages/iter_messages: server-side
            // search/filter/from_user/reply_to/min_id/max_id/
            // offset_date, limit=0 count-only, limit=None all
            // (capped), TotalList.total from the slice count.
            let peer_ref = peer(&action).await?;
            let limit_raw = action.get("limit").cloned()
                .unwrap_or(Json::Null);
            let count_only = limit_raw.as_i64() == Some(0);
            let wanted: usize = match limit_raw.as_i64() {
                Some(0) => 0,
                Some(n) if n > 0 => (n as usize).min(10_000),
                _ => 10_000,
            };
            let offset_id = action.get("offset_id")
                .and_then(Json::as_i64).unwrap_or(0) as i32;
            let offset_date = action.get("offset_date")
                .and_then(Json::as_i64).unwrap_or(0) as i32;
            let min_id = action.get("min_id")
                .and_then(Json::as_i64).unwrap_or(0) as i32;
            let max_id = action.get("max_id")
                .and_then(Json::as_i64).unwrap_or(0) as i32;
            let search = payload_str(&action, "search")
                .map(str::to_string);
            let filter = messages_filter(
                action.get("filter").and_then(Json::as_str))?;
            let reply_to = action.get("reply_to")
                .and_then(Json::as_i64).filter(|v| *v != 0)
                .map(|v| v as i32);
            let reverse = action.get("reverse")
                .and_then(Json::as_bool).unwrap_or(false);
            let from_user = match action.get("from_user") {
                Some(value) if value.is_object() => Some(
                    resolve_peer_ref(&client, session, value).await?),
                _ => None,
            };
            let peer_input: grammers_tl_types::enums::InputPeer =
                peer_ref.into();
            let needs_raw = search.is_some() || filter.is_some()
                || from_user.is_some() || reply_to.is_some()
                || min_id != 0 || max_id != 0 || offset_date != 0;
            if !needs_raw {
                api_gate("GetHistory")?;
                // Count first so .total is the chat total even
                // when only a page is returned.
                let count_result = client.invoke(
                    &f::messages::GetHistory {
                        peer: peer_input.clone(),
                        offset_id: 0,
                        offset_date: 0,
                        add_offset: 0,
                        limit: 1,
                        max_id: 0,
                        min_id: 0,
                        hash: 0,
                    }).await.map_err(err)?;
                let (_, total) = messages_page(count_result);
                if count_only {
                    return Ok(json!({"messages": [], "total": total}));
                }
                let mut iter = client.iter_messages(peer_ref)
                    .limit(wanted);
                if offset_id != 0 {
                    iter = iter.offset_id(offset_id);
                }
                if reverse {
                    iter = iter.reverse(true);
                }
                let mut out = Vec::new();
                while out.len() < wanted {
                    match iter.next().await.map_err(err)? {
                        Some(msg) => out.push(message_json(&msg)),
                        None => break,
                    }
                }
                return Ok(json!({"messages": out, "total": total}));
            }
            let mut out: Vec<Json> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            let mut total: i64 = 0;
            let mut cursor = offset_id;
            loop {
                let remaining = if count_only {
                    1
                } else {
                    wanted.saturating_sub(out.len()).min(100)
                };
                if remaining == 0 {
                    break;
                }
                let result = if let Some(msg_id) = reply_to {
                    api_gate("GetReplies")?;
                    client.invoke(&f::messages::GetReplies {
                        peer: peer_input.clone(),
                        msg_id,
                        offset_id: cursor,
                        offset_date,
                        add_offset: 0,
                        limit: remaining as i32,
                        max_id,
                        min_id,
                        hash: 0,
                    }).await.map_err(err)?
                } else {
                    api_gate("Search")?;
                    client.invoke(&f::messages::Search {
                        peer: peer_input.clone(),
                        q: search.clone().unwrap_or_default(),
                        from_id: from_user.map(Into::into),
                        saved_peer_id: None,
                        saved_reaction: None,
                        top_msg_id: None,
                        filter: filter.clone().unwrap_or(
                            grammers_tl_types::enums::MessagesFilter::InputMessagesFilterEmpty),
                        min_date: 0,
                        max_date: offset_date,
                        offset_id: cursor,
                        add_offset: 0,
                        limit: remaining as i32,
                        max_id,
                        min_id,
                        hash: 0,
                    }).await.map_err(err)?
                };
                let (page, page_total) = messages_page(result);
                total = page_total;
                if count_only || page.is_empty() {
                    break;
                }
                let mut added = 0usize;
                let mut last_id = cursor;
                for message in page {
                    let id = message.get("id")
                        .and_then(Json::as_i64).unwrap_or(0) as i32;
                    if id != 0 {
                        last_id = id;
                    }
                    if message.get("empty")
                        .and_then(Json::as_bool).unwrap_or(false)
                    {
                        continue;
                    }
                    if seen.insert(id) {
                        out.push(message);
                        added += 1;
                    }
                }
                if added == 0 || last_id == cursor {
                    break;
                }
                cursor = last_id;
                if out.len() >= wanted {
                    break;
                }
            }
            if count_only {
                out.clear();
            }
            if reverse {
                out.reverse();
            }
            Ok(json!({"messages": out, "total": total}))
        }
        "get_stories" => {
            let peer_ref = peer(&action).await?;
            let peer_input: grammers_tl_types::enums::InputPeer =
                peer_ref.into();
            let limit = action.get("limit").and_then(Json::as_i64)
                .filter(|v| *v > 0).map(|v| v as usize);
            let ids: Vec<i32> = action.get("ids")
                .and_then(Json::as_array)
                .map(|a| a.iter()
                    .filter_map(|v| v.as_i64().map(|i| i as i32))
                    .collect())
                .unwrap_or_default();
            if !ids.is_empty() {
                api_gate("GetStoriesById")?;
                let result = client.invoke(
                    &f::stories::GetStoriesById {
                        peer: peer_input,
                        id: ids,
                    }).await.map_err(err)?;
                let grammers_tl_types::enums::stories::Stories::Stories(t) = result;
                let stories: Vec<Json> = t.stories.iter()
                    .map(story_item_json).collect();
                return Ok(json!({
                    "stories": stories,
                    "total": t.count,
                }));
            }
            if payload_bool(&action, "archived")
                || payload_bool(&action, "pinned")
            {
                let archived = payload_bool(&action, "archived");
                let wanted = limit.unwrap_or(10_000).min(10_000);
                let mut out: Vec<Json> = Vec::new();
                let mut seen = std::collections::HashSet::new();
                let mut total: i64 = 0;
                let mut cursor = 0i32;
                loop {
                    let remaining = wanted.saturating_sub(out.len())
                        .min(100);
                    if remaining == 0 {
                        break;
                    }
                    let result = if archived {
                        api_gate("GetStoriesArchive")?;
                        client.invoke(&f::stories::GetStoriesArchive {
                            peer: peer_input.clone(),
                            offset_id: cursor,
                            limit: remaining as i32,
                        }).await.map_err(err)?
                    } else {
                        api_gate("GetPinnedStories")?;
                        client.invoke(&f::stories::GetPinnedStories {
                            peer: peer_input.clone(),
                            offset_id: cursor,
                            limit: remaining as i32,
                        }).await.map_err(err)?
                    };
                    let grammers_tl_types::enums::stories::Stories::Stories(t) = result;
                    total = t.count as i64;
                    if t.stories.is_empty() {
                        break;
                    }
                    let mut added = 0usize;
                    for story in &t.stories {
                        let value = story_item_json(story);
                        let id = value.get("id")
                            .and_then(Json::as_i64).unwrap_or(0);
                        if id != 0 {
                            cursor = id as i32;
                        }
                        if seen.insert(id) {
                            out.push(value);
                            added += 1;
                        }
                    }
                    if added == 0 {
                        break;
                    }
                }
                return Ok(json!({"stories": out, "total": total}));
            }
            api_gate("GetPeerStories")?;
            let result = client.invoke(&f::stories::GetPeerStories {
                peer: peer_input,
            }).await.map_err(err)?;
            let grammers_tl_types::enums::stories::PeerStories::Stories(wrapper) = result;
            let grammers_tl_types::enums::PeerStories::Stories(inner) =
                wrapper.stories;
            let mut stories: Vec<Json> = inner.stories.iter()
                .map(story_item_json).collect();
            let total = stories.len();
            if let Some(limit) = limit {
                stories.truncate(limit);
            }
            Ok(json!({"stories": stories, "total": total}))
        }
        "get_saved_gifts" => {
            let peer_ref = peer(&action).await?;
            let peer_input: grammers_tl_types::enums::InputPeer =
                peer_ref.into();
            let wanted = action.get("limit").and_then(Json::as_i64)
                .filter(|v| *v > 0).map(|v| v as usize)
                .unwrap_or(10_000).min(10_000);
            let mut out: Vec<Json> = Vec::new();
            let mut total: i64 = 0;
            let mut offset = String::new();
            loop {
                let remaining = wanted.saturating_sub(out.len())
                    .min(100);
                if remaining == 0 {
                    break;
                }
                api_gate("GetSavedStarGifts")?;
                let result = client.invoke(
                    &f::payments::GetSavedStarGifts {
                        exclude_unsaved: false,
                        exclude_saved: false,
                        exclude_unlimited: false,
                        exclude_unique: false,
                        sort_by_value: false,
                        exclude_upgradable: false,
                        exclude_unupgradable: false,
                        peer_color_available: false,
                        exclude_hosted: false,
                        peer: peer_input.clone(),
                        collection_id: None,
                        offset: offset.clone(),
                        limit: remaining as i32,
                    }).await.map_err(err)?;
                let grammers_tl_types::enums::payments::SavedStarGifts::Gifts(t) = result;
                total = t.count as i64;
                let page_len = t.gifts.len();
                out.extend(t.gifts.iter().map(saved_gift_json));
                match t.next_offset.filter(|o| !o.is_empty()) {
                    Some(next) if page_len > 0 && next != offset => {
                        offset = next;
                    }
                    _ => break,
                }
            }
            Ok(json!({"gifts": out, "total": total}))
        }
        "iter_dialogs" => {
            let limit = action.get("limit").and_then(Json::as_i64).unwrap_or(100).clamp(1, 1000) as usize;
            api_gate("GetDialogs")?;
            let mut iter = client.iter_dialogs();
            let mut out = Vec::new();
            while out.len() < limit {
                match iter.next().await.map_err(err)? {
                    Some(dialog) => out.push(entity_json_peer(dialog.peer())),
                    None => break,
                }
            }
            Ok(json!(out))
        }
        "iter_participants" => {
            let peer_ref = peer(&action).await?;
            let limit = action.get("limit").and_then(Json::as_i64).unwrap_or(200).clamp(1, 1000) as usize;
            api_gate("GetParticipants")?;
            let mut iter = client.iter_participants(peer_ref);
            let mut out = Vec::new();
            while out.len() < limit {
                match iter.next().await.map_err(err)? {
                    Some(participant) => {
                        out.push(entity_json_peer(&Peer::User(participant.user)))
                    }
                    None => break,
                }
            }
            Ok(json!(out))
        }
        "send_reaction" => {
            let peer_ref = peer(&action).await?;
            let message_id = action.get("message_id").and_then(Json::as_i64).unwrap_or(0) as i32;
            let mut reactions: Vec<grammers_tl_types::enums::Reaction> = Vec::new();
            if let Some(list) = action.get("reactions").and_then(Json::as_array) {
                for item in list {
                    if let Some(emoji) = item.as_str() {
                        reactions.push(grammers_tl_types::enums::Reaction::Emoji(
                            grammers_tl_types::types::ReactionEmoji { emoticon: emoji.to_string() },
                        ));
                    } else if let Some(id) = item.get("custom_emoji_id").and_then(Json::as_i64)
                        .or_else(|| item.get("document_id").and_then(Json::as_i64))
                    {
                        reactions.push(grammers_tl_types::enums::Reaction::CustomEmoji(
                            grammers_tl_types::types::ReactionCustomEmoji { document_id: id },
                        ));
                    }
                }
            }
            if reactions.is_empty() && !payload_bool(&action, "remove") {
                if let Some(id) = action.get("custom_emoji_id").and_then(Json::as_i64) {
                    reactions.push(grammers_tl_types::enums::Reaction::CustomEmoji(
                        grammers_tl_types::types::ReactionCustomEmoji { document_id: id },
                    ));
                } else if let Some(emoji) = payload_str(&action, "reaction") {
                    reactions.push(grammers_tl_types::enums::Reaction::Emoji(
                        grammers_tl_types::types::ReactionEmoji { emoticon: emoji.to_string() },
                    ));
                }
            }
            let peer_input: grammers_tl_types::enums::InputPeer = peer_ref.into();
            api_gate("SendReaction")?;
            client.invoke(&f::messages::SendReaction {
                big: payload_bool(&action, "big"),
                add_to_recent: action.get("add_to_recent").and_then(Json::as_bool).unwrap_or(true),
                peer: peer_input,
                msg_id: message_id,
                reaction: if reactions.is_empty() { None } else { Some(reactions) },
            }).await.map_err(err)?;
            Ok(json!(true))
        }
        "mark_read" => {
            let peer_ref = peer(&action).await?;
            let max_id = action.get("max_id").and_then(Json::as_i64).unwrap_or(0) as i32;
            api_gate("ReadHistory")?;
            if peer_ref.id.kind() == PeerKind::Channel {
                let channel: grammers_tl_types::enums::InputChannel = peer_ref.into();
                client.invoke(&f::channels::ReadHistory { channel, max_id }).await.map_err(err)?;
            } else if max_id > 0 {
                let peer_input: grammers_tl_types::enums::InputPeer = peer_ref.into();
                client.invoke(&f::messages::ReadHistory { peer: peer_input, max_id }).await.map_err(err)?;
            } else {
                client.mark_as_read(peer_ref).await.map_err(err)?;
            }
            Ok(json!(true))
        }
        "edit_folder" => {
            let peer_ref = peer(&action).await?;
            let folder_id = action.get("folder_id").and_then(Json::as_i64).unwrap_or(0) as i32;
            let peer_input: grammers_tl_types::enums::InputPeer = peer_ref.into();
            api_gate("EditPeerFolders")?;
            client.invoke(&f::folders::EditPeerFolders {
                folder_peers: vec![grammers_tl_types::enums::InputFolderPeer::Peer(
                    grammers_tl_types::types::InputFolderPeer { peer: peer_input, folder_id },
                )],
            }).await.map_err(err)?;
            Ok(json!(true))
        }
        "send_typing" => {
            let peer_ref = peer(&action).await?;
            let action_name = payload_str(&action, "action").unwrap_or("typing").to_lowercase();
            use grammers_tl_types::{enums::SendMessageAction as A, types as t};
            let send_action = match action_name.as_str() {
                "cancel" => A::SendMessageCancelAction,
                "record_audio" | "record_voice" => A::SendMessageRecordAudioAction,
                "upload_audio" | "upload_voice" => A::SendMessageUploadAudioAction(t::SendMessageUploadAudioAction { progress: 0 }),
                "upload_photo" => A::SendMessageUploadPhotoAction(t::SendMessageUploadPhotoAction { progress: 0 }),
                "record_video" => A::SendMessageRecordVideoAction,
                "upload_video" => A::SendMessageUploadVideoAction(t::SendMessageUploadVideoAction { progress: 0 }),
                "upload_document" | "upload_file" => A::SendMessageUploadDocumentAction(t::SendMessageUploadDocumentAction { progress: 0 }),
                "geo" | "location" => A::SendMessageGeoLocationAction,
                "choose_contact" => A::SendMessageChooseContactAction,
                "record_round" | "record_video_note" => A::SendMessageRecordRoundAction,
                "upload_round" | "upload_video_note" => A::SendMessageUploadRoundAction(t::SendMessageUploadRoundAction { progress: 0 }),
                "play_game" | "game" => A::SendMessageGamePlayAction,
                "choose_sticker" | "sticker" => A::SendMessageChooseStickerAction,
                _ => A::SendMessageTypingAction,
            };
            let peer_input: grammers_tl_types::enums::InputPeer = peer_ref.into();
            api_gate("SetTyping")?;
            client.invoke(&f::messages::SetTyping {
                peer: peer_input,
                top_msg_id: action.get("top_msg_id").and_then(Json::as_i64).map(|i| i as i32),
                action: send_action,
            }).await.map_err(err)?;
            Ok(json!(true))
        }
        "raw" => execute_raw_action(&client, &ctx, &action).await,
        other => Err(format!("RCUB_UNSUPPORTED_ACTION: {other}")),
    }
}

/// Raw TL requests Rust actually executes for
/// `await client(Request(...))`, as (namespace, request). Keep in
/// sync with the match in `execute_raw_action` and with the sidecar
/// `_RAW_FIELDS` table: the anti-drift test fails when a table entry
/// is neither here nor in `RAW_UNSUPPORTED` (audit_full/01).
const RAW_SUPPORTED: &[(&str, &str)] = &[
    ("account", "CheckUsernameRequest"),
    ("account", "UpdateStatusRequest"),
    ("account", "UpdateUsernameRequest"),
    ("bots", "CheckUsernameRequest"),
    ("channels", "CheckUsernameRequest"),
    ("channels", "CreateChannelRequest"),
    ("channels", "DeleteChannelRequest"),
    ("channels", "EditAdminRequest"),
    ("channels", "EditBannedRequest"),
    ("channels", "EditTitleRequest"),
    ("channels", "GetFullChannelRequest"),
    ("channels", "GetParticipantRequest"),
    ("channels", "GetParticipantsRequest"),
    ("channels", "InviteToChannelRequest"),
    ("channels", "JoinChannelRequest"),
    ("channels", "LeaveChannelRequest"),
    ("channels", "UpdateUsernameRequest"),
    ("contacts", "BlockRequest"),
    ("contacts", "ResolvePhoneRequest"),
    ("contacts", "ResolveUsernameRequest"),
    ("contacts", "SearchRequest"),
    ("contacts", "UnblockRequest"),
    ("messages", "CheckChatInviteRequest"),
    ("messages", "DeleteHistoryRequest"),
    ("messages", "DeleteMessagesRequest"),
    ("messages", "ForwardMessagesRequest"),
    ("messages", "GetCommonChatsRequest"),
    ("messages", "GetCustomEmojiDocumentsRequest"),
    ("messages", "GetDialogsRequest"),
    ("messages", "GetDiscussionMessageRequest"),
    ("messages", "GetHistoryRequest"),
    ("messages", "GetStickerSetRequest"),
    ("messages", "ImportChatInviteRequest"),
    ("messages", "ReadHistoryRequest"),
    ("messages", "SendReactionRequest"),
    ("messages", "UnpinAllMessagesRequest"),
    ("messages", "UpdatePinnedMessageRequest"),
    // No stickers namespace in TL: aliased to messages.getStickerSet.
    ("stickers", "GetStickerSetRequest"),
    ("users", "GetFullUserRequest"),
    ("users", "GetUsersRequest"),
    ("users", "GetSavedMusicRequest"),
    ("account", "GetNotifySettingsRequest"),
    ("account", "ResetNotifySettingsRequest"),
    ("account", "UpdateNotifySettingsRequest"),
    ("account", "UpdateProfileRequest"),
    ("channels", "DeleteHistoryRequest"),
    ("channels", "EditPhotoRequest"),
    ("channels", "ToggleAntiSpamRequest"),
    ("contacts", "DeleteContactsRequest"),
    ("contacts", "GetBlockedRequest"),
    ("folders", "EditPeerFoldersRequest"),
    ("help", "GetConfigRequest"),
    ("messages", "AddChatUserRequest"),
    ("messages", "CreateChatRequest"),
    ("messages", "CreateForumTopicRequest"),
    ("messages", "DeleteChatUserRequest"),
    ("messages", "EditChatAboutRequest"),
    ("messages", "EditChatAdminRequest"),
    ("messages", "EditChatPhotoRequest"),
    ("messages", "EditChatTitleRequest"),
    ("messages", "EditForumTopicRequest"),
    ("messages", "EditInlineBotMessageRequest"),
    ("messages", "EditMessageRequest"),
    ("messages", "ExportChatInviteRequest"),
    ("messages", "GetBotCallbackAnswerRequest"),
    ("messages", "GetForumTopicsByIDRequest"),
    ("messages", "GetForumTopicsRequest"),
    ("messages", "GetFullChatRequest"),
    ("messages", "GetMessagesViewsRequest"),
    ("messages", "SendMediaRequest"),
    ("messages", "SendMessageRequest"),
    ("messages", "SetBotCallbackAnswerRequest"),
    ("messages", "SetHistoryTTLRequest"),
    ("messages", "ToggleDialogPinRequest"),
    ("messages", "UploadMediaRequest"),
    ("photos", "DeletePhotosRequest"),
    ("photos", "GetUserPhotosRequest"),
    ("photos", "UploadProfilePhotoRequest"),
    ("functions", "PingRequest"),
];

/// `_RAW_FIELDS` entries with no Rust arm yet. Empty since the
/// second wave (audit_full/01 P1) landed; the anti-drift test
/// keeps it that way — a new table entry must land here or in
/// RAW_SUPPORTED, never silently unsupported.
#[cfg(test)]
const RAW_UNSUPPORTED: &[(&str, &str)] = &[
];

fn raw_kw<'a>(action: &'a Json, key: &str) -> Option<&'a Json> {
    action.get("kwargs").and_then(|k| k.get(key))
}

fn raw_str(action: &Json, key: &str) -> String {
    match raw_kw(action, key) {
        Some(Json::String(s)) => s.clone(),
        Some(Json::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn raw_opt_str(action: &Json, key: &str) -> Option<String> {
    raw_kw(action, key)
        .and_then(Json::as_str)
        .map(str::to_string)
        .filter(|s| !s.is_empty())
}

fn raw_bool(action: &Json, key: &str, default: bool) -> bool {
    raw_kw(action, key).and_then(Json::as_bool).unwrap_or(default)
}

fn raw_i64_opt(action: &Json, key: &str) -> Option<i64> {
    raw_kw(action, key).and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
    })
}

fn raw_i32(action: &Json, key: &str, default: i32) -> i32 {
    raw_i64_opt(action, key).map(|i| i as i32).unwrap_or(default)
}

fn raw_i64(action: &Json, key: &str, default: i64) -> i64 {
    raw_i64_opt(action, key).unwrap_or(default)
}

/// Vector<int>/Vector<long> kwarg: a list, or a single bare number.
fn raw_int_list(value: Option<&Json>) -> Vec<i64> {
    match value {
        Some(Json::Array(items)) => items.iter().filter_map(Json::as_i64).collect(),
        Some(v) => v.as_i64().into_iter().collect(),
        None => Vec::new(),
    }
}

/// bytes kwarg as the sidecar serializes it (`__bytes_b64__`), a
/// list of byte ints, or a plain string.
fn raw_bytes_value(value: Option<&Json>) -> Option<Vec<u8>> {
    let value = value?;
    if let Some(b64) = value.get("__bytes_b64__").and_then(Json::as_str) {
        return b64_decode(b64).ok();
    }
    if let Some(items) = value.as_array() {
        return Some(
            items
                .iter()
                .filter_map(Json::as_i64)
                .map(|i| i as u8)
                .collect(),
        );
    }
    value.as_str().map(|s| s.as_bytes().to_vec())
}

fn raw_stub_name(value: &Json) -> Option<&str> {
    value.get("__stub__").and_then(Json::as_str)
}

/// Field dict of a serialized stub TLObject: `fields` (stub table),
/// else `kwargs`, else the object itself.
fn raw_fields(value: &Json) -> &Json {
    if let Some(fields) = value.get("fields").filter(|f| f.is_object()) {
        return fields;
    }
    if let Some(kwargs) = value.get("kwargs").filter(|f| f.is_object()) {
        return kwargs;
    }
    value
}

fn raw_field_i64(value: &Json, key: &str) -> Option<i64> {
    raw_fields(value)
        .get(key)
        .and_then(Json::as_i64)
        .or_else(|| value.get(key).and_then(Json::as_i64))
}

fn raw_field_bool(value: &Json, key: &str) -> bool {
    raw_fields(value)
        .get(key)
        .and_then(Json::as_bool)
        .or_else(|| value.get(key).and_then(Json::as_bool))
        .unwrap_or(false)
}

fn raw_field_str<'a>(value: &'a Json, key: &str) -> Option<&'a str> {
    raw_fields(value)
        .get(key)
        .and_then(Json::as_str)
        .or_else(|| value.get(key).and_then(Json::as_str))
}

/// Pure peer decoder for the shapes the sidecar sends: bare int
/// (Bot API dialog id), Entity (`__entity__` + access_hash/kind),
/// InputChannel/InputUser/InputPeer* stubs (fields or `__entity__`),
/// Peer* (`__entity__`), InputUserSelf/InputPeerSelf. An explicit
/// access_hash wins over the session cache; without one the ref is
/// ambient and `raw_peer` upgrades it from the session when known.
/// None = empty/unknown shape (InputChannelEmpty, null, ...).
fn raw_peer_ref_value(value: &Json) -> Option<PeerRef> {
    use grammers_session::types::PeerAuth;
    if let Some(id) = value.as_i64() {
        return PeerId::from_bot_api_dialog_id(id).map(PeerId::to_ambient_ref);
    }
    if !value.is_object() {
        return None;
    }
    match raw_stub_name(value) {
        Some("InputUserSelf") | Some("InputPeerSelf") => {
            return Some(PeerId::self_user().to_ambient_ref());
        }
        Some("InputChannelEmpty") | Some("InputPeerEmpty") | Some("InputUserEmpty") => {
            return None;
        }
        _ => {}
    }
    if let Some(peer) = value.get("peer").filter(|p| p.is_object()) {
        if let Some(peer_ref) = raw_peer_ref_value(peer) {
            return Some(peer_ref);
        }
    }
    let kind = value.get("kind").and_then(Json::as_str).unwrap_or(
        match raw_stub_name(value) {
            Some("InputPeerChat") => "chat",
            Some("InputPeerUser") | Some("InputUser") => "user",
            Some("InputPeerChannel") | Some("InputChannel") => "channel",
            _ => "",
        },
    );
    let peer_id = if let Some(channel_id) = raw_field_i64(value, "channel_id") {
        if channel_id <= -1_000_000_000_000 {
            PeerId::from_bot_api_dialog_id(channel_id)
        } else {
            PeerId::channel(channel_id.abs())
        }
    } else if let Some(user_id) = raw_field_i64(value, "user_id") {
        PeerId::user(user_id.abs())
    } else if let Some(chat_id) = value
        .get("__entity__")
        .and_then(Json::as_i64)
        .or_else(|| raw_field_i64(value, "chat_id"))
    {
        if kind == "chat" && chat_id > 0 {
            PeerId::chat(chat_id)
        } else {
            PeerId::from_bot_api_dialog_id(chat_id)
        }
    } else if let Some(id) = raw_field_i64(value, "id") {
        match kind {
            "user" => PeerId::user(id.abs()),
            "chat" => PeerId::chat(id.abs()),
            "channel" => PeerId::channel(id.abs()),
            _ => PeerId::from_bot_api_dialog_id(id),
        }
    } else {
        None
    }?;
    let access_hash = raw_field_i64(value, "access_hash").unwrap_or(0);
    Some(PeerRef {
        id: peer_id,
        auth: PeerAuth::from_hash(access_hash),
    })
}

fn raw_username_value(value: &Json) -> Option<String> {
    let raw = value
        .as_str()
        .or_else(|| value.get("username").and_then(Json::as_str))?;
    let raw = raw.trim();
    // t.me/<name> links resolve like Telethon does; invite links
    // (+hash / joinchat/) are not peers and stay unresolved here.
    let name = match raw.split("t.me/").nth(1) {
        Some(rest) => rest.split(['/', '?']).next().unwrap_or_default(),
        None => raw,
    };
    let name = name.trim_start_matches('@');
    if name.is_empty() || name.starts_with('+') {
        None
    } else {
        loader::valid_username(name)
    }
}

async fn raw_peer(
    client: &Client,
    session: &Arc<SqliteSession>,
    value: Option<&Json>,
) -> Result<PeerRef, String> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Err("raw peer: empty".into());
    };
    if let Some(name) = raw_username_value(value) {
        return resolve_peer_ref(client, session, &json!({"username": name})).await;
    }
    if let Some(raw) = value.as_str().filter(|v| !v.trim().is_empty()) {
        // A bare string peer that is not a valid username/id.
        if raw.trim().parse::<i64>().is_err() {
            return Err(loader::cannot_find_entity(raw.trim()));
        }
    }
    let peer_ref = raw_peer_ref_value(value)
        .ok_or_else(|| format!("raw peer: cannot decode {value}"))?;
    // No explicit hash: prefer the session-cached ref (private
    // channels/users fail with hash=0 when Telegram has not seen
    // them in this session), else ambient.
    if peer_ref.auth.hash() == 0 && peer_ref.id.bot_api_dialog_id().is_some() {
        if let Ok(Some(cached)) = session.peer_ref(peer_ref.id).await {
            return Ok(cached);
        }
    }
    Ok(peer_ref)
}

/// Peer kwarg that may legitimately be InputPeerEmpty (GetDialogs
/// offset_peer): null/empty stub -> InputPeer::Empty.
async fn raw_input_peer_or_empty(
    client: &Client,
    session: &Arc<SqliteSession>,
    value: Option<&Json>,
) -> Result<grammers_tl_types::enums::InputPeer, String> {
    let empty = match value {
        None => true,
        Some(v) if v.is_null() => true,
        Some(v) => matches!(
            raw_stub_name(v),
            Some("InputPeerEmpty") | Some("InputChannelEmpty") | Some("InputUserEmpty")
        ),
    };
    if empty {
        return Ok(grammers_tl_types::enums::InputPeer::Empty);
    }
    Ok(raw_peer(client, session, value).await?.into())
}

async fn raw_peer_list(
    client: &Client,
    session: &Arc<SqliteSession>,
    value: Option<&Json>,
) -> Result<Vec<PeerRef>, String> {
    let mut out = Vec::new();
    match value {
        Some(Json::Array(items)) => {
            for item in items {
                out.push(raw_peer(client, session, Some(item)).await?);
            }
        }
        Some(single) if !single.is_null() => {
            out.push(raw_peer(client, session, Some(single)).await?);
        }
        _ => {}
    }
    Ok(out)
}

fn raw_input_channel(peer_ref: &PeerRef) -> grammers_tl_types::enums::InputChannel {
    grammers_tl_types::enums::InputChannel::Channel(
        grammers_tl_types::types::InputChannel {
            channel_id: peer_ref.id.bare_id().unwrap_or(0),
            access_hash: peer_ref.auth.hash(),
        },
    )
}

fn raw_admin_rights(value: Option<&Json>) -> grammers_tl_types::enums::ChatAdminRights {
    let get = |key: &str| value.map(|v| raw_field_bool(v, key)).unwrap_or(false);
    grammers_tl_types::enums::ChatAdminRights::Rights(
        grammers_tl_types::types::ChatAdminRights {
            change_info: get("change_info"),
            post_messages: get("post_messages"),
            edit_messages: get("edit_messages"),
            delete_messages: get("delete_messages"),
            ban_users: get("ban_users"),
            invite_users: get("invite_users"),
            pin_messages: get("pin_messages"),
            add_admins: get("add_admins"),
            anonymous: get("anonymous"),
            manage_call: get("manage_call"),
            other: get("other"),
            manage_topics: get("manage_topics"),
            post_stories: get("post_stories"),
            edit_stories: get("edit_stories"),
            delete_stories: get("delete_stories"),
            manage_direct_messages: get("manage_direct_messages"),
            manage_ranks: get("manage_ranks"),
            manage_linked_peers: get("manage_linked_peers"),
            manage_welcome_messages: get("manage_welcome_messages"),
        },
    )
}

fn raw_banned_rights(value: Option<&Json>) -> grammers_tl_types::enums::ChatBannedRights {
    let get = |key: &str| value.map(|v| raw_field_bool(v, key)).unwrap_or(false);
    grammers_tl_types::enums::ChatBannedRights::Rights(
        grammers_tl_types::types::ChatBannedRights {
            view_messages: get("view_messages"),
            send_messages: get("send_messages"),
            send_media: get("send_media"),
            send_stickers: get("send_stickers"),
            send_gifs: get("send_gifs"),
            send_games: get("send_games"),
            send_inline: get("send_inline"),
            embed_links: get("embed_links"),
            send_polls: get("send_polls"),
            change_info: get("change_info"),
            invite_users: get("invite_users"),
            pin_messages: get("pin_messages"),
            manage_topics: get("manage_topics"),
            send_photos: get("send_photos"),
            send_videos: get("send_videos"),
            send_roundvideos: get("send_roundvideos"),
            send_audios: get("send_audios"),
            send_voices: get("send_voices"),
            send_docs: get("send_docs"),
            send_plain: get("send_plain"),
            edit_rank: get("edit_rank"),
            send_reactions: get("send_reactions"),
            manage_linked_peers: get("manage_linked_peers"),
            until_date: value
                .and_then(|v| raw_field_i64(v, "until_date"))
                .unwrap_or(0) as i32,
        },
    )
}

/// Reaction list kwarg: absent/null -> None (remove reactions),
/// otherwise the decoded vector (emoji strings, document ids,
/// ReactionEmoji/ReactionCustomEmoji/ReactionPaid stubs).
fn raw_reactions(
    value: Option<&Json>,
) -> Option<Vec<grammers_tl_types::enums::Reaction>> {
    use grammers_tl_types::{enums::Reaction as R, types as t};
    let value = value.filter(|v| !v.is_null())?;
    let items: Vec<&Json> = match value {
        Json::Array(items) => items.iter().collect(),
        single => vec![single],
    };
    let mut out = Vec::new();
    for item in items {
        if let Some(emoji) = item.as_str() {
            out.push(R::Emoji(t::ReactionEmoji {
                emoticon: emoji.to_string(),
            }));
        } else if let Some(id) = item.as_i64() {
            out.push(R::CustomEmoji(t::ReactionCustomEmoji {
                document_id: id,
            }));
        } else if item.is_object() {
            match raw_stub_name(item) {
                Some("ReactionPaid") => out.push(R::Paid),
                Some("ReactionCustomEmoji") => out.push(R::CustomEmoji(
                    t::ReactionCustomEmoji {
                        document_id: raw_field_i64(item, "document_id").unwrap_or(0),
                    },
                )),
                _ => {
                    if let Some(id) = raw_field_i64(item, "document_id") {
                        out.push(R::CustomEmoji(t::ReactionCustomEmoji {
                            document_id: id,
                        }));
                    } else if let Some(emoji) = raw_field_str(item, "emoticon") {
                        out.push(R::Emoji(t::ReactionEmoji {
                            emoticon: emoji.to_string(),
                        }));
                    }
                }
            }
        }
    }
    Some(out)
}

fn raw_participants_filter(
    value: Option<&Json>,
) -> grammers_tl_types::enums::ChannelParticipantsFilter {
    use grammers_tl_types::{enums::ChannelParticipantsFilter as F, types as t};
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return F::ChannelParticipantsRecent;
    };
    let name = raw_stub_name(value)
        .or_else(|| value.as_str())
        .unwrap_or("ChannelParticipantsRecent");
    let q = raw_field_str(value, "q").unwrap_or_default().to_string();
    match name {
        "ChannelParticipantsAdmins" => F::ChannelParticipantsAdmins,
        "ChannelParticipantsBots" => F::ChannelParticipantsBots,
        "ChannelParticipantsKicked" => {
            F::ChannelParticipantsKicked(t::ChannelParticipantsKicked { q })
        }
        "ChannelParticipantsBanned" => {
            F::ChannelParticipantsBanned(t::ChannelParticipantsBanned { q })
        }
        "ChannelParticipantsSearch" => {
            F::ChannelParticipantsSearch(t::ChannelParticipantsSearch { q })
        }
        "ChannelParticipantsContacts" => {
            F::ChannelParticipantsContacts(t::ChannelParticipantsContacts { q })
        }
        "ChannelParticipantsMentions" => {
            F::ChannelParticipantsMentions(t::ChannelParticipantsMentions {
                q: if q.is_empty() { None } else { Some(q) },
                top_msg_id: raw_field_i64(value, "top_msg_id").map(|i| i as i32),
            })
        }
        _ => F::ChannelParticipantsRecent,
    }
}

fn raw_input_stickerset(
    value: Option<&Json>,
) -> Result<grammers_tl_types::enums::InputStickerSet, String> {
    use grammers_tl_types::{enums::InputStickerSet as S, types as t};
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Err("raw stickerset: empty".into());
    };
    if let Some(name) = value.as_str() {
        let short_name = name
            .split("addstickers/")
            .nth(1)
            .unwrap_or(name)
            .trim_matches('/')
            .to_string();
        return Ok(S::ShortName(t::InputStickerSetShortName { short_name }));
    }
    if let Some(id) = value.as_i64() {
        return Ok(S::Id(t::InputStickerSetId {
            id,
            access_hash: 0,
        }));
    }
    match raw_stub_name(value) {
        Some("InputStickerSetAnimatedEmoji") => Ok(S::AnimatedEmoji),
        Some("InputStickerSetDice") => Ok(S::Dice(t::InputStickerSetDice {
            emoticon: raw_field_str(value, "emoticon")
                .unwrap_or_default()
                .to_string(),
        })),
        Some("InputStickerSetEmpty") => Ok(S::Empty),
        _ => {
            if let Some(short_name) = raw_field_str(value, "short_name") {
                Ok(S::ShortName(t::InputStickerSetShortName {
                    short_name: short_name.to_string(),
                }))
            } else if let Some(id) = raw_field_i64(value, "id") {
                Ok(S::Id(t::InputStickerSetId {
                    id,
                    access_hash: raw_field_i64(value, "access_hash").unwrap_or(0),
                }))
            } else {
                Err(format!("raw stickerset: cannot decode {value}"))
            }
        }
    }
}

/// Invite hash kwarg: bare hash, `+hash`, or a t.me link.
fn raw_invite_hash(action: &Json) -> String {
    let raw = raw_str(action, "hash");
    let raw = raw.trim();
    let tail = raw
        .split("joinchat/")
        .nth(1)
        .or_else(|| raw.split("t.me/").nth(1))
        .unwrap_or(raw);
    tail.trim_matches('/')
        .trim_start_matches('+')
        .split(['/', '?'])
        .next()
        .unwrap_or_default()
        .to_string()
}

/// Namespace for dispatch: the sidecar sends it exactly; fall back
/// to parsing the module path for older payloads.
fn raw_namespace(action: &Json) -> String {
    if let Some(ns) = action
        .get("namespace")
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
    {
        return ns.to_string();
    }
    let module = action.get("module").and_then(Json::as_str).unwrap_or("");
    let parts: Vec<&str> = module.split('.').collect();
    if let Some(index) = parts.iter().position(|p| *p == "functions") {
        if let Some(ns) = parts.get(index + 1) {
            return ns.to_string();
        }
    }
    parts.last().copied().unwrap_or_default().to_string()
}

// --- raw result serializers -------------------------------------------

fn raw_peer_json(peer: &grammers_tl_types::enums::Peer) -> Json {
    json!({
        "type": match peer_kind_name(peer) {
            "user" => "PeerUser",
            "chat" => "PeerChat",
            _ => "PeerChannel",
        },
        "id": peer_bare(peer),
    })
}

fn raw_chat_id(peer: &grammers_tl_types::enums::Peer) -> i64 {
    match peer_kind_name(peer) {
        "channel" => -1_000_000_000_000 - peer_bare(peer),
        "chat" => -peer_bare(peer),
        _ => peer_bare(peer),
    }
}

fn raw_users_json(client: &Client, users: Vec<grammers_tl_types::enums::User>) -> Vec<Json> {
    users
        .into_iter()
        .map(|u| {
            entity_json_peer(&Peer::User(grammers_client::peer::User::from_raw(
                client, u,
            )))
        })
        .collect()
}

fn raw_chats_json(client: &Client, chats: Vec<grammers_tl_types::enums::Chat>) -> Vec<Json> {
    chats
        .into_iter()
        .map(|c| entity_json_peer(&Peer::from_raw(client, c)))
        .collect()
}

fn raw_document_json(doc: &grammers_tl_types::enums::Document) -> Json {
    let wrapper = grammers_tl_types::types::MessageMediaDocument {
        nopremium: false,
        spoiler: false,
        video: false,
        round: false,
        voice: false,
        document: Some(doc.clone()),
        alt_documents: None,
        video_cover: None,
        video_timestamp: None,
        ttl_seconds: None,
    };
    let mut out = document_json(&wrapper, document_kind(&wrapper));
    if let grammers_tl_types::enums::Document::Document(inner) = doc {
        for attr in &inner.attributes {
            if let grammers_tl_types::enums::DocumentAttribute::CustomEmoji(t) = attr {
                if let Some(obj) = out.as_object_mut() {
                    obj.insert("kind".into(), json!("custom_emoji"));
                    obj.insert("alt".into(), json!(t.alt));
                }
            }
        }
    }
    out
}

fn raw_media_json(media: &grammers_tl_types::enums::MessageMedia) -> Json {
    use grammers_tl_types::enums::MessageMedia as M;
    match media {
        M::Photo(photo) => {
            let mut value = photo_json(photo);
            value["ttl_seconds"] = json!(photo.ttl_seconds);
            value["live_photo"] = json!(photo.live_photo);
            value["video"] = match &photo.video {
                Some(doc) => raw_document_enum_json(doc),
                None => Json::Null,
            };
            value["photo"] = match &photo.photo {
                Some(inner) => raw_photo_json(inner),
                None => Json::Null,
            };
            value
        }
        M::Document(doc) => {
            let mut value = document_json(doc, document_kind(doc));
            value["document"] = match &doc.document {
                Some(inner) => raw_document_enum_json(inner),
                None => Json::Null,
            };
            value["spoiler"] = json!(doc.spoiler);
            value["ttl_seconds"] = json!(doc.ttl_seconds);
            value
        }
        M::Geo(geo) => json!({"kind": "geo",
            "lat": match &geo.geo {
                grammers_tl_types::enums::GeoPoint::Point(p) => p.lat,
                _ => 0.0,
            },
            "long": match &geo.geo {
                grammers_tl_types::enums::GeoPoint::Point(p) => p.long,
                _ => 0.0,
            }}),
        M::Contact(c) => json!({"kind": "contact",
            "phone_number": c.phone_number, "first_name": c.first_name,
            "last_name": c.last_name, "vcard": c.vcard,
            "user_id": c.user_id}),
        M::Dice(d) => json!({"kind": "dice", "emoticon": d.emoticon,
                             "value": d.value}),
        M::WebPage(w) => {
            let mut value = webpage_json(&w.webpage);
            value["webpage"] = webpage_json(&w.webpage);
            value
        }
        M::PaidMedia(t) => json!({
            "kind": "paid_media", "stars_amount": t.stars_amount,
            "extended_media": t.extended_media.iter().map(|ext| {
                match ext {
                    grammers_tl_types::enums::MessageExtendedMedia::Media(m) =>
                        json!({"__type__": "MessageExtendedMedia",
                               "media": raw_media_json(&m.media)}),
                    grammers_tl_types::enums::MessageExtendedMedia::Preview(p) =>
                        json!({"__type__": "MessageExtendedMediaPreview",
                               "w": p.w, "h": p.h,
                               "video_duration": p.video_duration}),
                }
            }).collect::<Vec<_>>(),
        }),
        M::Story(t) => json!({
            "kind": "story", "id": t.id,
            "peer": peer_json(&t.peer),
            "story": t.story.as_ref().map(story_item_json),
        }),
        M::Poll(_) => json!({"kind": "poll"}),
        M::Venue(v) => json!({"kind": "venue", "title": v.title,
                              "address": v.address}),
        M::Empty => Json::Null,
        _ => json!({"kind": "media"}),
    }
}

/// TL Message -> sidecar message dict (the shape `_raw_result`
/// turns into an Event): text/entities/media/reply/reactions kept,
/// service messages included like Telethon, empty ones marked.
fn raw_message_json(message: &grammers_tl_types::enums::Message) -> Json {
    use grammers_tl_types::enums::Message as M;
    match message {
        M::Message(m) => {
            let media = m.media.as_ref().map(raw_media_json).unwrap_or(Json::Null);
            let kind = media
                .get("kind")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string();
            let slot = |name: &str| {
                if kind == name {
                    media.clone()
                } else {
                    Json::Null
                }
            };
            let reply_to_msg_id = match &m.reply_to {
                Some(grammers_tl_types::enums::MessageReplyHeader::Header(h)) => {
                    h.reply_to_msg_id
                }
                _ => None,
            };
            let reactions = match &m.reactions {
                Some(grammers_tl_types::enums::MessageReactions::Reactions(r)) => r
                    .results
                    .iter()
                    .map(|count| {
                        let grammers_tl_types::enums::ReactionCount::Count(count) = count;
                        let reaction = match &count.reaction {
                            grammers_tl_types::enums::Reaction::Emoji(e) => {
                                json!({"emoticon": e.emoticon})
                            }
                            grammers_tl_types::enums::Reaction::CustomEmoji(e) => {
                                json!({"document_id": e.document_id})
                            }
                            grammers_tl_types::enums::Reaction::Paid => {
                                json!({"paid": true})
                            }
                            grammers_tl_types::enums::Reaction::Empty => Json::Null,
                        };
                        json!({"reaction": reaction, "count": count.count,
                               "chosen_order": count.chosen_order})
                    })
                    .collect::<Vec<_>>(),
                None => Vec::new(),
            };
            json!({
                "id": m.id,
                "chat_id": raw_chat_id(&m.peer_id),
                "peer": raw_peer_json(&m.peer_id),
                "sender_id": m.from_id.as_ref().map(peer_bare).unwrap_or(0),
                "text": m.message,
                "raw_text": m.message,
                "entities": m.entities.as_deref().unwrap_or(&[]).iter()
                    .map(entity_json).collect::<Vec<_>>(),
                "date": m.date,
                "edit_date": m.edit_date,
                "outgoing": m.out,
                "mentioned": m.mentioned,
                "pinned": m.pinned,
                "silent": m.silent,
                "post": m.post,
                "via_bot_id": m.via_bot_id,
                "views": m.views,
                "forwards": m.forwards,
                "grouped_id": m.grouped_id,
                "reply_to_msg_id": reply_to_msg_id,
                "media": media,
                "photo": slot("photo"),
                "video": slot("video"),
                "document": slot("document"),
                "audio": slot("audio"),
                "voice": slot("voice"),
                "sticker": slot("sticker"),
                "gif": slot("gif"),
                "reactions": reactions,
                "noforwards": m.noforwards,
                "rich_message": m.rich_message.as_ref()
                    .map(rich_message_json),
            })
        }
        M::Service(m) => json!({
            "id": m.id,
            "chat_id": raw_chat_id(&m.peer_id),
            "peer": raw_peer_json(&m.peer_id),
            "sender_id": m.from_id.as_ref().map(peer_bare).unwrap_or(0),
            "text": "",
            "raw_text": "",
            "date": m.date,
            "outgoing": m.out,
            "action": format!("{:?}", m.action)
                .split(['(', ' ']).next().unwrap_or("").to_string(),
            "service": true,
        }),
        M::Empty(m) => json!({
            "id": m.id,
            "chat_id": m.peer_id.as_ref().map(raw_chat_id).unwrap_or(0),
            "text": "",
            "raw_text": "",
            "empty": true,
        }),
    }
}

/// Updates envelope split into (chats, users, message dicts) —
/// pure, so serializers are unit-testable without a client.
fn raw_updates_parts(
    updates: grammers_tl_types::enums::Updates,
) -> (
    Vec<grammers_tl_types::enums::Chat>,
    Vec<grammers_tl_types::enums::User>,
    Vec<Json>,
) {
    use grammers_tl_types::enums::{Update as U, Updates as Us};
    let (chats, users, list) = match updates {
        Us::Updates(u) => (u.chats, u.users, u.updates),
        Us::Combined(u) => (u.chats, u.users, u.updates),
        Us::UpdateShort(u) => (Vec::new(), Vec::new(), vec![u.update]),
        _ => (Vec::new(), Vec::new(), Vec::new()),
    };
    let mut messages = Vec::new();
    for update in &list {
        match update {
            U::NewMessage(u) => messages.push(raw_message_json(&u.message)),
            U::NewChannelMessage(u) => messages.push(raw_message_json(&u.message)),
            U::EditMessage(u) => messages.push(raw_message_json(&u.message)),
            U::EditChannelMessage(u) => messages.push(raw_message_json(&u.message)),
            _ => {}
        }
    }
    (chats, users, messages)
}

fn updates_json(client: &Client, updates: grammers_tl_types::enums::Updates) -> Json {
    let (chats, users, messages) = raw_updates_parts(updates);
    json!({
        "__raw__": true,
        "chats": raw_chats_json(client, chats),
        "users": raw_users_json(client, users),
        "messages": messages,
    })
}

fn raw_affected_messages_json(
    affected: grammers_tl_types::enums::messages::AffectedMessages,
) -> Json {
    let grammers_tl_types::enums::messages::AffectedMessages::Messages(t) = affected;
    json!({"__raw__": true, "__type__": "AffectedMessages",
           "pts": t.pts, "pts_count": t.pts_count})
}

fn raw_affected_history_json(
    affected: grammers_tl_types::enums::messages::AffectedHistory,
) -> Json {
    let grammers_tl_types::enums::messages::AffectedHistory::History(t) = affected;
    json!({"__raw__": true, "__type__": "AffectedHistory",
           "pts": t.pts, "pts_count": t.pts_count, "offset": t.offset})
}

fn raw_chat_invite_join_json(
    client: &Client,
    result: grammers_tl_types::enums::messages::ChatInviteJoinResult,
) -> Json {
    use grammers_tl_types::enums::messages::ChatInviteJoinResult as J;
    match result {
        J::Ok(t) => {
            let mut out = updates_json(client, t.updates);
            if let Some(obj) = out.as_object_mut() {
                obj.insert("__type__".into(), json!("ChatInviteJoinResultOk"));
            }
            out
        }
        J::WebView(t) => json!({
            "__raw__": true,
            "__type__": "ChatInviteJoinResultWebView",
            "bot_id": t.bot_id,
            "query_id": t.query_id,
            "users": raw_users_json(client, t.users),
            "chats": [],
            "messages": [],
        }),
    }
}

fn raw_invited_users_json(
    client: &Client,
    result: grammers_tl_types::enums::messages::InvitedUsers,
) -> Json {
    let grammers_tl_types::enums::messages::InvitedUsers::Users(t) = result;
    let missing: Vec<Json> = t
        .missing_invitees
        .iter()
        .map(|invitee| {
            let grammers_tl_types::enums::MissingInvitee::Invitee(i) = invitee;
            json!({"user_id": i.user_id,
                   "premium_would_allow_invite": i.premium_would_allow_invite,
                   "premium_required_for_pm": i.premium_required_for_pm})
        })
        .collect();
    let mut out = updates_json(client, t.updates);
    if let Some(obj) = out.as_object_mut() {
        obj.insert("__type__".into(), json!("InvitedUsers"));
        obj.insert("missing_invitees".into(), Json::Array(missing));
    }
    out
}

fn raw_participant_json(
    participant: &grammers_tl_types::enums::ChannelParticipant,
) -> Json {
    use grammers_tl_types::enums::ChannelParticipant as CP;
    match participant {
        CP::Participant(t) => json!({
            "__type__": "ChannelParticipant", "type": "member",
            "user_id": t.user_id, "date": t.date, "rank": t.rank,
        }),
        CP::ParticipantSelf(t) => json!({
            "__type__": "ChannelParticipantSelf", "type": "member",
            "user_id": t.user_id, "inviter_id": t.inviter_id,
            "date": t.date, "rank": t.rank, "is_self": true,
            "via_request": t.via_request,
        }),
        CP::Creator(t) => json!({
            "__type__": "ChannelParticipantCreator", "type": "creator",
            "user_id": t.user_id, "rank": t.rank,
            "admin_rights": match &t.admin_rights {
                grammers_tl_types::enums::ChatAdminRights::Rights(r) =>
                    admin_rights_json(r),
            },
        }),
        CP::Admin(t) => json!({
            "__type__": "ChannelParticipantAdmin", "type": "admin",
            "user_id": t.user_id, "inviter_id": t.inviter_id,
            "promoted_by": t.promoted_by, "date": t.date,
            "rank": t.rank, "can_edit": t.can_edit, "is_self": t.is_self,
            "admin_rights": match &t.admin_rights {
                grammers_tl_types::enums::ChatAdminRights::Rights(r) =>
                    admin_rights_json(r),
            },
        }),
        CP::Banned(t) => json!({
            "__type__": "ChannelParticipantBanned", "type": "banned",
            "peer": raw_peer_json(&t.peer),
            "user_id": peer_bare(&t.peer),
            "kicked_by": t.kicked_by, "date": t.date,
            "rank": t.rank, "left": t.left,
            "banned_rights": match &t.banned_rights {
                grammers_tl_types::enums::ChatBannedRights::Rights(r) =>
                    banned_rights_json(r),
            },
        }),
        CP::Left(t) => json!({
            "__type__": "ChannelParticipantLeft", "type": "left",
            "peer": raw_peer_json(&t.peer),
            "user_id": peer_bare(&t.peer),
        }),
    }
}

fn raw_resolved_peer_json(
    client: &Client,
    resolved: grammers_tl_types::enums::contacts::ResolvedPeer,
) -> Json {
    let grammers_tl_types::enums::contacts::ResolvedPeer::Peer(resolved) = resolved;
    json!({
        "__raw__": true,
        "peer": raw_peer_json(&resolved.peer),
        "users": raw_users_json(client, resolved.users),
        "chats": raw_chats_json(client, resolved.chats),
    })
}

fn raw_messages_result_json(
    client: &Client,
    result: grammers_tl_types::enums::messages::Messages,
) -> Json {
    use grammers_tl_types::enums::messages::Messages as Ms;
    let (messages, chats, users, count, pts) = match result {
        Ms::Messages(t) => (t.messages, t.chats, t.users, None, None),
        Ms::Slice(t) => (t.messages, t.chats, t.users, Some(t.count), None),
        Ms::ChannelMessages(t) => {
            (t.messages, t.chats, t.users, Some(t.count), Some(t.pts))
        }
        Ms::NotModified(t) => (Vec::new(), Vec::new(), Vec::new(), Some(t.count), None),
    };
    json!({
        "__raw__": true,
        "count": count,
        "pts": pts,
        "messages": messages.iter().map(raw_message_json).collect::<Vec<_>>(),
        "chats": raw_chats_json(client, chats),
        "users": raw_users_json(client, users),
    })
}

fn raw_dialogs_result_json(
    client: &Client,
    result: grammers_tl_types::enums::messages::Dialogs,
) -> Json {
    use grammers_tl_types::enums::messages::Dialogs as D;
    let (dialogs, messages, chats, users, count) = match result {
        D::Dialogs(t) => (t.dialogs, t.messages, t.chats, t.users, None),
        D::Slice(t) => (t.dialogs, t.messages, t.chats, t.users, Some(t.count)),
        D::NotModified(t) => (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Some(t.count)),
    };
    let dialogs: Vec<Json> = dialogs
        .iter()
        .filter_map(|dialog| {
            let grammers_tl_types::enums::Dialog::Dialog(d) = dialog else {
                return None;
            };
            Some(json!({
                "peer": raw_peer_json(&d.peer),
                "chat_id": raw_chat_id(&d.peer),
                "top_message": d.top_message,
                "read_inbox_max_id": d.read_inbox_max_id,
                "read_outbox_max_id": d.read_outbox_max_id,
                "unread_count": d.unread_count,
                "unread_mentions_count": d.unread_mentions_count,
                "unread_reactions_count": d.unread_reactions_count,
                "pinned": d.pinned,
                "unread_mark": d.unread_mark,
                "folder_id": d.folder_id,
                "pts": d.pts,
                "ttl_period": d.ttl_period,
            }))
        })
        .collect();
    json!({
        "__raw__": true,
        "count": count,
        "dialogs": dialogs,
        "messages": messages.iter().map(raw_message_json).collect::<Vec<_>>(),
        "chats": raw_chats_json(client, chats),
        "users": raw_users_json(client, users),
    })
}


// --- raw second wave (audit_full/01 P1): decoders/serializers ----

fn raw_i32_opt(action: &Json, key: &str) -> Option<i32> {
    raw_i64_opt(action, key).map(|v| v as i32)
}

/// Field lookup in a stub/dict value (Option form of raw_fields).
fn raw_field<'a>(value: Option<&'a Json>, key: &str) -> Option<&'a Json> {
    let value = value?;
    raw_fields(value)
        .get(key)
        .or_else(|| value.get(key))
        .filter(|v| !v.is_null())
}

fn raw_stub(value: Option<&Json>) -> Option<&str> {
    value.and_then(|v| raw_stub_name(v))
}

fn raw_field_i64_opt(value: Option<&Json>, key: &str) -> Option<i64> {
    raw_field(value, key).and_then(Json::as_i64)
}

fn raw_field_bool_opt(value: Option<&Json>, key: &str) -> bool {
    raw_field(value, key).and_then(Json::as_bool).unwrap_or(false)
}

fn raw_field_str_opt<'a>(value: Option<&'a Json>, key: &str) -> Option<&'a str> {
    raw_field(value, key).and_then(Json::as_str)
}

fn raw_sound(value: Option<&Json>) -> Option<grammers_tl_types::enums::NotificationSound> {
    use grammers_tl_types::{enums::NotificationSound as S, types as t};
    let value = value?;
    match raw_stub(Some(value)).or_else(|| value.as_str()) {
        Some("NotificationSoundDefault") | Some("default") => Some(S::Default),
        Some("NotificationSoundNone") | Some("none") => Some(S::None),
        Some("NotificationSoundLocal") => Some(S::Local(t::NotificationSoundLocal {
            title: raw_field_str_opt(Some(value), "title").unwrap_or_default().to_string(),
            data: raw_field_str_opt(Some(value), "data").unwrap_or_default().to_string(),
        })),
        Some("NotificationSoundRingtone") => {
            Some(S::Ringtone(t::NotificationSoundRingtone {
                id: raw_field_i64_opt(Some(value), "id").unwrap_or(0),
            }))
        }
        _ => None,
    }
}

fn raw_notify_settings(
    value: Option<&Json>,
) -> grammers_tl_types::enums::InputPeerNotifySettings {
    let opt_bool = |k: &str| raw_field(value, k).and_then(Json::as_bool);
    // Old Telethon split sounds per platform; layer 233 has one.
    let sound = ["sound", "ios_sound", "android_sound", "other_sound"]
        .iter()
        .find_map(|k| raw_sound(raw_field(value, k)));
    let stories_sound = [
        "stories_sound",
        "stories_ios_sound",
        "stories_android_sound",
        "stories_other_sound",
    ]
    .iter()
    .find_map(|k| raw_sound(raw_field(value, k)));
    grammers_tl_types::enums::InputPeerNotifySettings::Settings(
        grammers_tl_types::types::InputPeerNotifySettings {
            show_previews: opt_bool("show_previews"),
            silent: opt_bool("silent"),
            mute_until: raw_field_i64_opt(value, "mute_until").map(|v| v as i32),
            sound,
            stories_muted: opt_bool("stories_muted"),
            stories_hide_sender: opt_bool("stories_hide_sender"),
            stories_sound,
        },
    )
}

async fn raw_notify_peer(
    client: &Client,
    session: &Arc<SqliteSession>,
    value: Option<&Json>,
) -> Result<grammers_tl_types::enums::InputNotifyPeer, String> {
    use grammers_tl_types::{enums::InputNotifyPeer as N, types as t};
    Ok(match raw_stub(value) {
        Some("InputNotifyUsers") => N::InputNotifyUsers,
        Some("InputNotifyChats") => N::InputNotifyChats,
        Some("InputNotifyBroadcasts") => N::InputNotifyBroadcasts,
        Some("InputNotifyForumTopic") => N::InputNotifyForumTopic(t::InputNotifyForumTopic {
            peer: raw_peer(client, session, raw_field(value, "peer")).await?.into(),
            top_msg_id: raw_field_i64_opt(value, "top_msg_id").unwrap_or(0) as i32,
        }),
        Some("InputNotifyPeer") => N::Peer(t::InputNotifyPeer {
            peer: raw_peer(client, session, raw_field(value, "peer")).await?.into(),
        }),
        _ => N::Peer(t::InputNotifyPeer {
            peer: raw_peer(client, session, value).await?.into(),
        }),
    })
}

fn raw_input_photo(value: Option<&Json>) -> grammers_tl_types::enums::InputPhoto {
    use grammers_tl_types::{enums::InputPhoto as P, types as t};
    if matches!(raw_stub(value), Some("InputPhotoEmpty")) {
        return P::Empty;
    }
    // _Media dict: {__media__: {kind: photo, id, access_hash, ...}}
    let inner = value.and_then(|v| v.get("__media__"));
    let src = inner.map(Some).unwrap_or(value);
    P::Photo(t::InputPhoto {
        id: raw_field_i64_opt(src, "id")
            .or_else(|| value.and_then(Json::as_i64))
            .unwrap_or(0),
        access_hash: raw_field_i64_opt(src, "access_hash").unwrap_or(0),
        file_reference: raw_field(src, "file_reference")
            .and_then(|v| match v {
                Json::String(s) => b64_decode(s).ok(),
                other => raw_bytes_value(Some(other)),
            })
            .unwrap_or_default(),
    })
}

fn raw_input_document(value: Option<&Json>) -> grammers_tl_types::enums::InputDocument {
    use grammers_tl_types::{enums::InputDocument as D, types as t};
    if matches!(raw_stub(value), Some("InputDocumentEmpty")) {
        return D::Empty;
    }
    let inner = value.and_then(|v| v.get("__media__"));
    let src = inner.map(Some).unwrap_or(value);
    D::Document(t::InputDocument {
        id: raw_field_i64_opt(src, "id")
            .or_else(|| value.and_then(Json::as_i64))
            .unwrap_or(0),
        access_hash: raw_field_i64_opt(src, "access_hash").unwrap_or(0),
        file_reference: raw_field(src, "file_reference")
            .and_then(|v| match v {
                Json::String(s) => b64_decode(s).ok(),
                other => raw_bytes_value(Some(other)),
            })
            .unwrap_or_default(),
    })
}

/// InputFile from an upload_file token, an InputFile/InputFileBig
/// stub, or a local path (uploaded on the spot).
async fn raw_input_file(
    client: &Client,
    ctx: &ActionCtx,
    value: Option<&Json>,
) -> Result<grammers_tl_types::enums::InputFile, String> {
    use grammers_tl_types::{enums::InputFile as F, types as t};
    let value = value.ok_or("raw: missing file")?;
    match raw_stub(Some(value)) {
        Some("InputFile") => {
            return Ok(F::File(t::InputFile {
                id: raw_field_i64_opt(Some(value), "id").unwrap_or(0),
                parts: raw_field_i64_opt(Some(value), "parts").unwrap_or(0) as i32,
                name: raw_field_str_opt(Some(value), "name").unwrap_or_default().to_string(),
                md5_checksum: raw_field_str_opt(Some(value), "md5_checksum")
                    .unwrap_or_default()
                    .to_string(),
            }));
        }
        Some("InputFileBig") => {
            return Ok(F::Big(t::InputFileBig {
                id: raw_field_i64_opt(Some(value), "id").unwrap_or(0),
                parts: raw_field_i64_opt(Some(value), "parts").unwrap_or(0) as i32,
                name: raw_field_str_opt(Some(value), "name").unwrap_or_default().to_string(),
            }));
        }
        _ => {}
    }
    let token = value
        .get("__uploaded__")
        .and_then(Json::as_str)
        .or_else(|| value.get("uploaded_token").and_then(Json::as_str));
    if let Some(token) = token {
        if let Some(handle) = ctx.uploaded.lock().await.get(token).cloned() {
            return Ok(handle.uploaded.raw);
        }
    }
    let path = value
        .get("path")
        .and_then(Json::as_str)
        .or_else(|| value.as_str())
        .ok_or("raw: file is neither an uploaded handle nor a path")?;
    let (uploaded, _, _, _) =
        upload_payload_file(client, &json!({"file_path": path})).await?;
    Ok(uploaded.raw)
}

async fn raw_chat_photo(
    client: &Client,
    ctx: &ActionCtx,
    value: Option<&Json>,
) -> Result<grammers_tl_types::enums::InputChatPhoto, String> {
    use grammers_tl_types::{enums::InputChatPhoto as P, types as t};
    match raw_stub(value) {
        Some("InputChatPhotoEmpty") => Ok(P::Empty),
        Some("InputChatPhoto") => Ok(P::Photo(t::InputChatPhoto {
            id: raw_input_photo(raw_field(value, "id")),
        })),
        Some("InputChatUploadedPhoto") => Ok(P::InputChatUploadedPhoto(t::InputChatUploadedPhoto {
            file: match raw_field(value, "file") {
                Some(file) => Some(raw_input_file(client, ctx, Some(file)).await?),
                None => None,
            },
            video: match raw_field(value, "video") {
                Some(video) => Some(raw_input_file(client, ctx, Some(video)).await?),
                None => None,
            },
            video_start_ts: raw_field(value, "video_start_ts").and_then(Json::as_f64),
            video_emoji_markup: None,
        })),
        _ => {
            // _Media photo dict / uploaded handle / path.
            if value.map(|v| v.get("__media__").is_some()).unwrap_or(false) {
                return Ok(P::Photo(t::InputChatPhoto {
                    id: raw_input_photo(value),
                }));
            }
            Ok(P::InputChatUploadedPhoto(t::InputChatUploadedPhoto {
                file: Some(raw_input_file(client, ctx, value).await?),
                video: None,
                video_start_ts: None,
                video_emoji_markup: None,
            }))
        }
    }
}

fn raw_document_attributes(
    value: Option<&Json>,
) -> Vec<grammers_tl_types::enums::DocumentAttribute> {
    use grammers_tl_types::{enums::DocumentAttribute as A, types as t};
    let mut out = Vec::new();
    let Some(Json::Array(items)) = value else { return out };
    for item in items {
        let v = Some(item);
        match raw_stub(v).unwrap_or_default() {
            "DocumentAttributeFilename" => out.push(A::Filename(
                t::DocumentAttributeFilename {
                    file_name: raw_field_str_opt(v, "file_name")
                        .unwrap_or_default()
                        .to_string(),
                },
            )),
            "DocumentAttributeImageSize" => out.push(A::ImageSize(
                t::DocumentAttributeImageSize {
                    w: raw_field_i64_opt(v, "w").unwrap_or(0) as i32,
                    h: raw_field_i64_opt(v, "h").unwrap_or(0) as i32,
                },
            )),
            "DocumentAttributeAnimated" => out.push(A::Animated),
            "DocumentAttributeSticker" => out.push(A::Sticker(
                t::DocumentAttributeSticker {
                    mask: raw_field_bool_opt(v, "mask"),
                    alt: raw_field_str_opt(v, "alt").unwrap_or_default().to_string(),
                    stickerset: raw_input_stickerset(raw_field(v, "stickerset")).unwrap_or(grammers_tl_types::enums::InputStickerSet::Empty),
                    mask_coords: None,
                },
            )),
            "DocumentAttributeVideo" => out.push(A::Video(t::DocumentAttributeVideo {
                round_message: raw_field_bool_opt(v, "round_message"),
                supports_streaming: raw_field_bool_opt(v, "supports_streaming"),
                nosound: raw_field_bool_opt(v, "nosound"),
                duration: raw_field(v, "duration").and_then(Json::as_f64).unwrap_or(0.0),
                w: raw_field_i64_opt(v, "w").unwrap_or(0) as i32,
                h: raw_field_i64_opt(v, "h").unwrap_or(0) as i32,
                preload_prefix_size: None,
                video_start_ts: None,
                video_codec: None,
            })),
            "DocumentAttributeAudio" => out.push(A::Audio(t::DocumentAttributeAudio {
                voice: raw_field_bool_opt(v, "voice"),
                duration: raw_field_i64_opt(v, "duration").unwrap_or(0) as i32,
                title: raw_field_str_opt(v, "title").map(str::to_string),
                performer: raw_field_str_opt(v, "performer").map(str::to_string),
                waveform: raw_field(v, "waveform")
                    .and_then(|w| raw_bytes_value(Some(w))),
            })),
            "DocumentAttributeCustomEmoji" => out.push(A::CustomEmoji(
                t::DocumentAttributeCustomEmoji {
                    free: raw_field_bool_opt(v, "free"),
                    text_color: raw_field_bool_opt(v, "text_color"),
                    alt: raw_field_str_opt(v, "alt").unwrap_or_default().to_string(),
                    stickerset: raw_input_stickerset(raw_field(v, "stickerset")).unwrap_or(grammers_tl_types::enums::InputStickerSet::Empty),
                },
            )),
            _ => {}
        }
    }
    out
}

/// InputMedia stub / _Media dict / uploaded handle / path-or-URL
/// string -> TL InputMedia. Unknown stub kinds fail honestly.
async fn raw_input_media(
    client: &Client,
    ctx: &ActionCtx,
    value: Option<&Json>,
) -> Result<grammers_tl_types::enums::InputMedia, String> {
    use grammers_tl_types::{enums::InputMedia as M, types as t};
    let value = value.ok_or("raw: missing media")?;
    if let Some(text) = value.as_str() {
        let payload = if text.starts_with("http://") || text.starts_with("https://") {
            json!({"file_url": text})
        } else {
            json!({"file_path": text})
        };
        return build_input_media(client, ctx, &payload).await;
    }
    if value.get("__media__").is_some() {
        let reference = value.get("__media__").cloned().unwrap_or(Json::Null);
        if let Some(media) =
            media_ref_input(client, ctx, &json!({}), &reference).await?
        {
            return Ok(media);
        }
        return Err("raw: media dict has no id".into());
    }
    if value.get("__uploaded__").is_some() || value.get("uploaded_token").is_some() {
        let token = value
            .get("__uploaded__")
            .and_then(Json::as_str)
            .or_else(|| value.get("uploaded_token").and_then(Json::as_str))
            .unwrap_or_default();
        return build_input_media(client, ctx, &json!({"uploaded_token": token}))
            .await;
    }
    let v = Some(value);
    let spoiler = raw_field_bool_opt(v, "spoiler");
    let ttl = raw_field_i64_opt(v, "ttl_seconds").map(|n| n as i32);
    Ok(match raw_stub(v).unwrap_or_default() {
        "InputMediaEmpty" => M::Empty,
        "InputMediaWebPage" => M::WebPage(t::InputMediaWebPage {
            force_large_media: raw_field_bool_opt(v, "force_large_media"),
            force_small_media: raw_field_bool_opt(v, "force_small_media"),
            optional: raw_field(v, "optional").and_then(Json::as_bool).unwrap_or(true),
            url: raw_field_str_opt(v, "url").unwrap_or_default().to_string(),
        }),
        "InputMediaPhoto" => M::Photo(t::InputMediaPhoto {
            spoiler,
            live_photo: false,
            id: raw_input_photo(raw_field(v, "id")),
            ttl_seconds: ttl,
            video: None,
        }),
        "InputMediaDocument" => M::Document(t::InputMediaDocument {
            spoiler,
            id: raw_input_document(raw_field(v, "id")),
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: ttl,
            query: raw_field_str_opt(v, "query").map(str::to_string),
        }),
        "InputMediaPhotoExternal" => M::PhotoExternal(t::InputMediaPhotoExternal {
            spoiler,
            url: raw_field_str_opt(v, "url").unwrap_or_default().to_string(),
            ttl_seconds: ttl,
        }),
        "InputMediaDocumentExternal" => {
            M::DocumentExternal(t::InputMediaDocumentExternal {
                spoiler,
                url: raw_field_str_opt(v, "url").unwrap_or_default().to_string(),
                ttl_seconds: ttl,
                video_cover: None,
                video_timestamp: None,
            })
        }
        "InputMediaUploadedPhoto" => M::UploadedPhoto(t::InputMediaUploadedPhoto {
            spoiler,
            live_photo: false,
            file: raw_input_file(client, ctx, raw_field(v, "file")).await?,
            stickers: None,
            ttl_seconds: ttl,
            video: None,
        }),
        "InputMediaUploadedDocument" => {
            M::UploadedDocument(t::InputMediaUploadedDocument {
                nosound_video: raw_field_bool_opt(v, "nosound_video"),
                force_file: raw_field_bool_opt(v, "force_file"),
                spoiler,
                file: raw_input_file(client, ctx, raw_field(v, "file")).await?,
                thumb: match raw_field(v, "thumb") {
                    Some(thumb) => {
                        Some(raw_input_file(client, ctx, Some(thumb)).await?)
                    }
                    None => None,
                },
                mime_type: raw_field_str_opt(v, "mime_type")
                    .unwrap_or("application/octet-stream")
                    .to_string(),
                attributes: raw_document_attributes(raw_field(v, "attributes")),
                stickers: None,
                video_cover: None,
                video_timestamp: None,
                ttl_seconds: ttl,
            })
        }
        "InputMediaDice" => M::Dice(t::InputMediaDice {
            emoticon: raw_field_str_opt(v, "emoticon").unwrap_or_default().to_string(),
        }),
        "InputMediaGeoPoint" => M::GeoPoint(t::InputMediaGeoPoint {
            geo_point: raw_geo_point(raw_field(v, "geo_point")),
        }),
        "InputMediaGeoLive" => M::GeoLive(t::InputMediaGeoLive {
            stopped: raw_field_bool_opt(v, "stopped"),
            geo_point: raw_geo_point(raw_field(v, "geo_point")),
            heading: raw_field_i64_opt(v, "heading").map(|n| n as i32),
            period: raw_field_i64_opt(v, "period").map(|n| n as i32),
            proximity_notification_radius: raw_field_i64_opt(
                v,
                "proximity_notification_radius",
            )
            .map(|n| n as i32),
        }),
        "InputMediaContact" => M::Contact(t::InputMediaContact {
            phone_number: raw_field_str_opt(v, "phone_number")
                .unwrap_or_default()
                .to_string(),
            first_name: raw_field_str_opt(v, "first_name")
                .unwrap_or_default()
                .to_string(),
            last_name: raw_field_str_opt(v, "last_name").unwrap_or_default().to_string(),
            vcard: raw_field_str_opt(v, "vcard").unwrap_or_default().to_string(),
        }),
        "InputMediaVenue" => M::Venue(t::InputMediaVenue {
            geo_point: raw_geo_point(raw_field(v, "geo_point")),
            title: raw_field_str_opt(v, "title").unwrap_or_default().to_string(),
            address: raw_field_str_opt(v, "address").unwrap_or_default().to_string(),
            provider: raw_field_str_opt(v, "provider").unwrap_or_default().to_string(),
            venue_id: raw_field_str_opt(v, "venue_id").unwrap_or_default().to_string(),
            venue_type: raw_field_str_opt(v, "venue_type")
                .unwrap_or_default()
                .to_string(),
        }),
        "InputMediaStory" => M::Story(t::InputMediaStory {
            peer: raw_peer(client, &ctx.session, raw_field(v, "peer")).await?.into(),
            id: raw_field_i64_opt(v, "id").unwrap_or(0) as i32,
        }),
        other => {
            return Err(format!(
                "RCUB_UNSUPPORTED_RAW_MEDIA: {}",
                if other.is_empty() { "unknown" } else { other }
            ));
        }
    })
}

fn raw_geo_point(value: Option<&Json>) -> grammers_tl_types::enums::InputGeoPoint {
    grammers_tl_types::enums::InputGeoPoint::Point(
        grammers_tl_types::types::InputGeoPoint {
            lat: raw_field(value, "lat").and_then(Json::as_f64).unwrap_or(0.0),
            long: raw_field(value, "long").and_then(Json::as_f64).unwrap_or(0.0),
            accuracy_radius: raw_field_i64_opt(value, "accuracy_radius")
                .map(|n| n as i32),
        },
    )
}

async fn raw_reply_to(
    client: &Client,
    session: &Arc<SqliteSession>,
    value: Option<&Json>,
) -> Result<Option<grammers_tl_types::enums::InputReplyTo>, String> {
    use grammers_tl_types::{enums::InputReplyTo as R, types as t};
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    if let Some(id) = value.as_i64() {
        return Ok(Some(R::Message(t::InputReplyToMessage {
            reply_to_msg_id: id as i32,
            top_msg_id: None,
            reply_to_peer_id: None,
            quote_text: None,
            quote_entities: None,
            quote_offset: None,
            monoforum_peer_id: None,
            todo_item_id: None,
            poll_option: None,
            quote_rich: None,
        })));
    }
    let v = Some(value);
    Ok(Some(match raw_stub(v).unwrap_or_default() {
        "InputReplyToMonoForum" => R::MonoForum(t::InputReplyToMonoForum {
            monoforum_peer_id: raw_peer(
                client,
                session,
                raw_field(v, "monoforum_peer_id"),
            )
            .await?
            .into(),
        }),
        "InputReplyToStory" => R::Story(t::InputReplyToStory {
            peer: raw_peer(client, session, raw_field(v, "peer")).await?.into(),
            story_id: raw_field_i64_opt(v, "story_id").unwrap_or(0) as i32,
        }),
        _ => R::Message(t::InputReplyToMessage {
            reply_to_msg_id: raw_field_i64_opt(v, "reply_to_msg_id").unwrap_or(0) as i32,
            top_msg_id: raw_field_i64_opt(v, "reply_to_top_id")
                .or_else(|| raw_field_i64_opt(v, "top_msg_id"))
                .map(|n| n as i32),
            reply_to_peer_id: match raw_field(v, "reply_to_peer_id") {
                Some(peer) => Some(raw_peer(client, session, Some(peer)).await?.into()),
                None => None,
            },
            quote_text: raw_field_str_opt(v, "quote_text").map(str::to_string),
            quote_entities: raw_entities(raw_field(v, "quote_entities")),
            quote_offset: raw_field_i64_opt(v, "quote_offset").map(|n| n as i32),
            monoforum_peer_id: None,
            todo_item_id: None,
            poll_option: None,
            quote_rich: None,
        }),
    }))
}

fn raw_entities(
    value: Option<&Json>,
) -> Option<Vec<grammers_tl_types::enums::MessageEntity>> {
    use grammers_tl_types::{enums::MessageEntity as E, types as t};
    let items = value?.as_array()?;
    let mut out = Vec::new();
    for item in items {
        let v = Some(item);
        let offset = raw_field_i64_opt(v, "offset").unwrap_or(0) as i32;
        let length = raw_field_i64_opt(v, "length").unwrap_or(0) as i32;
        // Sidecar _MessageEntity: {__stub__: MessageEntityBold,
        // fields: {type: bold, offset, length, ...}}
        let kind = raw_field_str_opt(v, "type")
            .map(str::to_string)
            .or_else(|| {
                raw_stub(v).map(|name| {
                    name.trim_start_matches("MessageEntity").to_lowercase()
                })
            })
            .unwrap_or_default();
        out.push(match kind.as_str() {
            "mention" => E::Mention(t::MessageEntityMention { offset, length }),
            "hashtag" => E::Hashtag(t::MessageEntityHashtag { offset, length }),
            "botcommand" | "bot_command" => {
                E::BotCommand(t::MessageEntityBotCommand { offset, length })
            }
            "url" => E::Url(t::MessageEntityUrl { offset, length }),
            "email" => E::Email(t::MessageEntityEmail { offset, length }),
            "bold" => E::Bold(t::MessageEntityBold { offset, length }),
            "italic" => E::Italic(t::MessageEntityItalic { offset, length }),
            "code" => E::Code(t::MessageEntityCode { offset, length }),
            "pre" => E::Pre(t::MessageEntityPre {
                offset,
                length,
                language: raw_field_str_opt(v, "language")
                    .unwrap_or_default()
                    .to_string(),
            }),
            "texturl" | "text_url" => E::TextUrl(t::MessageEntityTextUrl {
                offset,
                length,
                url: raw_field_str_opt(v, "url").unwrap_or_default().to_string(),
            }),
            "mentionname" | "mention_name" => {
                E::MentionName(t::MessageEntityMentionName {
                    offset,
                    length,
                    user_id: raw_field_i64_opt(v, "user_id").unwrap_or(0),
                })
            }
            "phone" => E::Phone(t::MessageEntityPhone { offset, length }),
            "cashtag" => E::Cashtag(t::MessageEntityCashtag { offset, length }),
            "underline" => {
                E::Underline(t::MessageEntityUnderline { offset, length })
            }
            "strike" | "strikethrough" => {
                E::Strike(t::MessageEntityStrike { offset, length })
            }
            "blockquote" => E::Blockquote(t::MessageEntityBlockquote {
                collapsed: raw_field_bool_opt(v, "collapsed"),
                offset,
                length,
            }),
            "bankcard" | "bank_card" => {
                E::BankCard(t::MessageEntityBankCard { offset, length })
            }
            "spoiler" => E::Spoiler(t::MessageEntitySpoiler { offset, length }),
            "customemoji" | "custom_emoji" => {
                E::CustomEmoji(t::MessageEntityCustomEmoji {
                    offset,
                    length,
                    document_id: raw_field_i64_opt(v, "document_id").unwrap_or(0),
                })
            }
            _ => E::Unknown(t::MessageEntityUnknown { offset, length }),
        });
    }
    if out.is_empty() { None } else { Some(out) }
}

/// ReplyInlineMarkup stub (rows of KeyboardButton* stubs) -> TL.
/// Other markup kinds fail honestly instead of being dropped.
fn raw_reply_markup(
    value: Option<&Json>,
) -> Result<Option<grammers_tl_types::enums::ReplyMarkup>, String> {
    use grammers_tl_types::{enums as e, types as t};
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let rows_value = raw_field(Some(value), "rows")
        .or_else(|| value.as_array().map(|_| value));
    let Some(Json::Array(rows)) = rows_value else {
        return Err("RCUB_UNSUPPORTED_RAW_MARKUP: no rows".into());
    };
    let mut out_rows = Vec::new();
    for row in rows {
        let buttons = match &row {
            Json::Array(items) => items.clone(),
            other => match raw_field(Some(other), "buttons") {
                Some(Json::Array(items)) => items.clone(),
                _ => vec![(*other).clone()],
            },
        };
        let mut out_buttons = Vec::new();
        for button in &buttons {
            let v = Some(button);
            let text = raw_field_str_opt(v, "text").unwrap_or_default().to_string();
            let kind = match raw_stub(v).unwrap_or_default() {
                "KeyboardButtonCallback" => {
                    e::InlineButtonType::Callback(t::InlineButtonTypeCallback {
                        requires_password: raw_field_bool_opt(v, "requires_password"),
                        data: raw_field(v, "data")
                            .and_then(|d| {
                                raw_bytes_value(Some(d)).or_else(|| {
                                    d.as_str().map(|s| s.as_bytes().to_vec())
                                })
                            })
                            .unwrap_or_default(),
                    })
                }
                "KeyboardButtonUrl" => {
                    e::InlineButtonType::Url(t::InlineButtonTypeUrl {
                        url: raw_field_str_opt(v, "url").unwrap_or_default().to_string(),
                    })
                }
                "KeyboardButtonWebView" | "KeyboardButtonSimpleWebView" => {
                    e::InlineButtonType::WebView(t::InlineButtonTypeWebView {
                        url: raw_field_str_opt(v, "url").unwrap_or_default().to_string(),
                    })
                }
                "KeyboardButtonSwitchInline" => {
                    e::InlineButtonType::SwitchInline(
                        t::InlineButtonTypeSwitchInline {
                            same_peer: raw_field_bool_opt(v, "same_peer"),
                            query: raw_field_str_opt(v, "query")
                                .unwrap_or_default()
                                .to_string(),
                            peer_types: None,
                        },
                    )
                }
                "KeyboardButtonCopy" => {
                    e::InlineButtonType::Copy(t::InlineButtonTypeCopy {
                        copy_text: raw_field_str_opt(v, "copy_text")
                            .unwrap_or_default()
                            .to_string(),
                    })
                }
                "KeyboardButtonGame" => e::InlineButtonType::Game,
                other => {
                    return Err(format!(
                        "RCUB_UNSUPPORTED_RAW_MARKUP: {}",
                        if other.is_empty() { "unknown button" } else { other }
                    ));
                }
            };
            out_buttons.push(e::KeyboardInlineButton::Button(
                t::KeyboardInlineButton { style: None, text, r#type: kind },
            ));
        }
        if !out_buttons.is_empty() {
            out_rows.push(e::KeyboardInlineButtonRow::Row(
                t::KeyboardInlineButtonRow { buttons: out_buttons },
            ));
        }
    }
    if out_rows.is_empty() {
        return Ok(None);
    }
    Ok(Some(e::ReplyMarkup::ReplyInlineMarkup(
        t::ReplyInlineMarkup { force_reply: false, rows: out_rows },
    )))
}

fn raw_quick_reply_shortcut(
    value: Option<&Json>,
) -> Option<grammers_tl_types::enums::InputQuickReplyShortcut> {
    use grammers_tl_types::{enums::InputQuickReplyShortcut as Q, types as t};
    let value = value.filter(|v| !v.is_null())?;
    if let Some(shortcut) = value.as_str() {
        return Some(Q::Shortcut(t::InputQuickReplyShortcut {
            shortcut: shortcut.to_string(),
        }));
    }
    if let Some(id) = raw_field_i64_opt(Some(value), "shortcut_id") {
        return Some(Q::Id(t::InputQuickReplyShortcutId {
            shortcut_id: id as i32,
        }));
    }
    raw_field_str_opt(Some(value), "shortcut").map(|shortcut| {
        Q::Shortcut(t::InputQuickReplyShortcut {
            shortcut: shortcut.to_string(),
        })
    })
}

/// InputRichMessageHTML/Markdown stub or {html}/{markdown} dict.
fn raw_rich_message(
    value: Option<&Json>,
) -> Result<Option<grammers_tl_types::enums::InputRichMessage>, String> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let v = Some(value);
    let html = raw_field_str_opt(v, "html").or_else(|| raw_field_str_opt(v, "rich_html"));
    let markdown = raw_field_str_opt(v, "markdown")
        .or_else(|| raw_field_str_opt(v, "rich_markdown"));
    if html.is_none() && markdown.is_none() {
        return Err(
            "RCUB_UNSUPPORTED_RAW_RICH: only html/markdown rich_message".into(),
        );
    }
    let options = inline::RichOptions {
        rtl: raw_field_bool_opt(v, "rtl"),
        noautolink: raw_field_bool_opt(v, "noautolink"),
    };
    inline::build_input_rich_message(html, markdown, None, &[], options)
        .map(Some)
        .map_err(|e| e.to_string())
}

fn notify_settings_json(
    settings: &grammers_tl_types::enums::PeerNotifySettings,
) -> Json {
    let grammers_tl_types::enums::PeerNotifySettings::Settings(s) = settings;
    let sound = |value: &Option<grammers_tl_types::enums::NotificationSound>| {
        value.as_ref().map(|sound| match sound {
            grammers_tl_types::enums::NotificationSound::Default => {
                json!({"__type__": "NotificationSoundDefault"})
            }
            grammers_tl_types::enums::NotificationSound::None => {
                json!({"__type__": "NotificationSoundNone"})
            }
            grammers_tl_types::enums::NotificationSound::Local(t) => json!({
                "__type__": "NotificationSoundLocal",
                "title": t.title, "data": t.data,
            }),
            grammers_tl_types::enums::NotificationSound::Ringtone(t) => json!({
                "__type__": "NotificationSoundRingtone", "id": t.id,
            }),
        })
    };
    json!({
        "__type__": "PeerNotifySettings",
        "show_previews": s.show_previews,
        "silent": s.silent,
        "mute_until": s.mute_until,
        "sound": sound(&s.ios_sound),
        "ios_sound": sound(&s.ios_sound),
        "android_sound": sound(&s.android_sound),
        "other_sound": sound(&s.other_sound),
        "stories_muted": s.stories_muted,
        "stories_hide_sender": s.stories_hide_sender,
        "stories_sound": sound(&s.stories_ios_sound),
        "stories_ios_sound": sound(&s.stories_ios_sound),
        "stories_android_sound": sound(&s.stories_android_sound),
        "stories_other_sound": sound(&s.stories_other_sound),
    })
}

fn exported_invite_json(
    invite: &grammers_tl_types::enums::ExportedChatInvite,
) -> Json {
    match invite {
        grammers_tl_types::enums::ExportedChatInvite::ChatInviteExported(t) => json!({
            "__raw__": true,
            "__type__": "ChatInviteExported",
            "link": t.link,
            "admin_id": t.admin_id,
            "date": t.date,
            "start_date": t.start_date,
            "expire_date": t.expire_date,
            "usage_limit": t.usage_limit,
            "usage": t.usage,
            "requested": t.requested,
            "title": t.title,
            "revoked": t.revoked,
            "permanent": t.permanent,
            "request_needed": t.request_needed,
        }),
        grammers_tl_types::enums::ExportedChatInvite::ChatInvitePublicJoinRequests => json!({
            "__raw__": true,
            "__type__": "ChatInvitePublicJoinRequests",
            "link": Json::Null,
        }),
    }
}

fn full_chat_json(full: &grammers_tl_types::enums::ChatFull) -> Json {
    use grammers_tl_types::enums::ChatFull as F;
    match full {
        F::Full(t) => json!({
            "__type__": "ChatFull",
            "id": t.id,
            "about": t.about,
            "pinned_msg_id": t.pinned_msg_id,
            "folder_id": t.folder_id,
            "ttl_period": t.ttl_period,
            "notify_settings": notify_settings_json(&t.notify_settings),
            "exported_invite": t.exported_invite.as_ref().map(exported_invite_json),
            "chat_photo": t.chat_photo.as_ref().map(raw_photo_json),
        }),
        F::ChannelFull(t) => json!({
            "__type__": "ChannelFull",
            "id": t.id,
            "about": t.about,
            "participants_count": t.participants_count,
            "admins_count": t.admins_count,
            "kicked_count": t.kicked_count,
            "banned_count": t.banned_count,
            "online_count": t.online_count,
            "read_inbox_max_id": t.read_inbox_max_id,
            "read_outbox_max_id": t.read_outbox_max_id,
            "unread_count": t.unread_count,
            "pinned_msg_id": t.pinned_msg_id,
            "linked_chat_id": t.linked_chat_id,
            "folder_id": t.folder_id,
            "ttl_period": t.ttl_period,
            "slowmode_seconds": t.slowmode_seconds,
            "pts": t.pts,
            "can_view_participants": t.can_view_participants,
            "can_set_username": t.can_set_username,
            "hidden_prehistory": t.hidden_prehistory,
            "antispam": t.antispam,
            "notify_settings": notify_settings_json(&t.notify_settings),
            "exported_invite": t.exported_invite.as_ref().map(exported_invite_json),
            "chat_photo": raw_photo_json(&t.chat_photo),
        }),
        F::CommunityFull(_) => json!({"__type__": "CommunityFull"}),
    }
}

fn full_user_json(full: &grammers_tl_types::enums::UserFull) -> Json {
    let grammers_tl_types::enums::UserFull::Full(t) = full;
    json!({
        "__type__": "UserFull",
        "id": t.id,
        "about": t.about,
        "blocked": t.blocked,
        "phone_calls_available": t.phone_calls_available,
        "phone_calls_private": t.phone_calls_private,
        "can_pin_message": t.can_pin_message,
        "has_scheduled": t.has_scheduled,
        "video_calls_available": t.video_calls_available,
        "voice_messages_forbidden": t.voice_messages_forbidden,
        "translations_disabled": t.translations_disabled,
        "pinned_msg_id": t.pinned_msg_id,
        "common_chats_count": t.common_chats_count,
        "folder_id": t.folder_id,
        "ttl_period": t.ttl_period,
        "private_forward_name": t.private_forward_name,
        "personal_channel_id": t.personal_channel_id,
        "notify_settings": notify_settings_json(&t.notify_settings),
        "profile_photo": t.profile_photo.as_ref().map(raw_photo_json),
        "personal_photo": t.personal_photo.as_ref().map(raw_photo_json),
        "fallback_photo": t.fallback_photo.as_ref().map(raw_photo_json),
    })
}

fn forum_topic_json(topic: &grammers_tl_types::enums::ForumTopic) -> Json {
    use grammers_tl_types::enums::ForumTopic as T;
    match topic {
        T::Topic(t) => json!({
            "__type__": "ForumTopic",
            "id": t.id,
            "date": t.date,
            "peer": raw_peer_json(&t.peer),
            "title": t.title,
            "icon_color": t.icon_color,
            "icon_emoji_id": t.icon_emoji_id,
            "top_message": t.top_message,
            "read_inbox_max_id": t.read_inbox_max_id,
            "read_outbox_max_id": t.read_outbox_max_id,
            "unread_count": t.unread_count,
            "unread_mentions_count": t.unread_mentions_count,
            "unread_reactions_count": t.unread_reactions_count,
            "unread_poll_votes_count": t.unread_poll_votes_count,
            "from_id": raw_peer_json(&t.from_id),
            "my": t.my,
            "closed": t.closed,
            "pinned": t.pinned,
            "hidden": t.hidden,
            "title_missing": t.title_missing,
            "notify_settings": notify_settings_json(&t.notify_settings),
        }),
        T::Deleted(t) => json!({
            "__type__": "ForumTopicDeleted", "id": t.id,
        }),
    }
}

fn forum_topics_json(
    client: &Client,
    result: grammers_tl_types::enums::messages::ForumTopics,
) -> Json {
    let grammers_tl_types::enums::messages::ForumTopics::Topics(t) = result;
    json!({
        "__raw__": true,
        "count": t.count,
        "pts": t.pts,
        "topics": t.topics.iter().map(forum_topic_json).collect::<Vec<_>>(),
        "messages": t.messages.iter().map(raw_message_json).collect::<Vec<_>>(),
        "chats": raw_chats_json(client, t.chats),
        "users": raw_users_json(client, t.users),
    })
}

/// Known raw TL constructors modules call via `await client(Request(...))`.
/// Dispatch is by exact (namespace, request); api_gate runs once on
/// entry for every arm, supported or not.
async fn execute_raw_action(
    client: &Client,
    ctx: &ActionCtx,
    action: &Json,
) -> Result<Json, String> {
    use grammers_tl_types::functions as f;
    let session = &ctx.session;
    let request = action.get("request").and_then(Json::as_str).unwrap_or_default();
    api_gate(request.trim_end_matches("Request"))?;
    let module = action.get("module").and_then(Json::as_str).unwrap_or_default();
    let namespace = raw_namespace(action);
    // stickers.GetStickerSetRequest does not exist in TL; alias it.
    let namespace = if namespace == "stickers" && request == "GetStickerSetRequest" {
        "messages".to_string()
    } else {
        namespace
    };
    let err = |e: grammers_client::InvocationError| e.to_string();
    match (namespace.as_str(), request) {
        ("account", "CheckUsernameRequest") => {
            let free = client
                .invoke(&f::account::CheckUsername { username: raw_str(action, "username") })
                .await
                .map_err(err)?;
            Ok(json!(free))
        }
        ("bots", "CheckUsernameRequest") => {
            // Layer 233: bots.checkUsername(additional, username).
            // Old Telethon positional (bot, username) lands the name
            // in `additional`; kwargs bot= is ignored.
            let username = raw_opt_str(action, "username")
                .or_else(|| raw_opt_str(action, "additional"))
                .unwrap_or_default();
            let free = client
                .invoke(&f::bots::CheckUsername {
                    additional: raw_bool(action, "additional", false),
                    username,
                })
                .await
                .map_err(err)?;
            Ok(json!(free))
        }
        ("channels", "CheckUsernameRequest") => {
            let channel = match raw_kw(action, "channel").filter(|v| !v.is_null()) {
                Some(value)
                    if !matches!(raw_stub_name(value), Some("InputChannelEmpty")) =>
                {
                    raw_input_channel(&raw_peer(client, session, Some(value)).await?)
                }
                _ => grammers_tl_types::enums::InputChannel::Empty,
            };
            let free = client
                .invoke(&f::channels::CheckUsername {
                    channel,
                    username: raw_str(action, "username"),
                })
                .await
                .map_err(err)?;
            Ok(json!(free))
        }
        ("contacts", "ResolveUsernameRequest") => {
            let raw_name = raw_str(action, "username");
            let Some(username) = loader::valid_username(&raw_name)
            else {
                return Err(loader::cannot_find_entity(&raw_name));
            };
            let resolved = client
                .invoke(&f::contacts::ResolveUsername {
                    username,
                    referer: raw_opt_str(action, "referer"),
                })
                .await
                .map_err(|_| loader::cannot_find_entity(&raw_name))?;
            Ok(raw_resolved_peer_json(client, resolved))
        }
        ("contacts", "ResolvePhoneRequest") => {
            let resolved = client
                .invoke(&f::contacts::ResolvePhone {
                    phone: raw_str(action, "phone"),
                })
                .await
                .map_err(err)?;
            Ok(raw_resolved_peer_json(client, resolved))
        }
        ("contacts", "SearchRequest") => {
            let found = client
                .invoke(&f::contacts::Search {
                    broadcasts: raw_bool(action, "broadcasts", false),
                    bots: raw_bool(action, "bots", false),
                    q: raw_str(action, "q"),
                    limit: raw_i32(action, "limit", 10),
                })
                .await
                .map_err(err)?;
            let grammers_tl_types::enums::contacts::Found::Found(found) = found;
            Ok(json!({
                "__raw__": true,
                "my_results": found.my_results.iter().map(raw_peer_json).collect::<Vec<_>>(),
                "results": found.results.iter().map(raw_peer_json).collect::<Vec<_>>(),
                "chats": raw_chats_json(client, found.chats),
                "users": raw_users_json(client, found.users),
            }))
        }
        ("channels", "CreateChannelRequest") => {
            let updates = client
                .invoke(&f::channels::CreateChannel {
                    broadcast: raw_bool(action, "broadcast", false),
                    megagroup: raw_bool(action, "megagroup", false),
                    for_import: raw_bool(action, "for_import", false),
                    forum: raw_bool(action, "forum", false),
                    title: raw_str(action, "title"),
                    about: raw_str(action, "about"),
                    geo_point: None,
                    address: raw_opt_str(action, "address"),
                    ttl_period: raw_i64_opt(action, "ttl_period").map(|i| i as i32),
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("channels", "UpdateUsernameRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let ok = client
                .invoke(&f::channels::UpdateUsername {
                    channel: raw_input_channel(&peer_ref),
                    username: raw_str(action, "username"),
                })
                .await
                .map_err(err)?;
            Ok(json!(ok))
        }
        ("account", "UpdateUsernameRequest") => {
            let user = client
                .invoke(&f::account::UpdateUsername { username: raw_str(action, "username") })
                .await
                .map_err(err)?;
            Ok(json!({"__raw__": true,
                      "user": entity_json_peer(&Peer::User(grammers_client::peer::User::from_raw(client, user)))}))
        }
        ("account", "UpdateStatusRequest") => {
            let ok = client.invoke(&f::account::UpdateStatus {
                offline: raw_bool(action, "offline", false),
            }).await.map_err(err)?;
            Ok(json!(ok))
        }
        ("messages", "GetDiscussionMessageRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let discussion = client
                .invoke(&f::messages::GetDiscussionMessage {
                    peer: peer_ref.into(),
                    msg_id: raw_i32(action, "msg_id", 0),
                })
                .await
                .map_err(err)?;
            let grammers_tl_types::enums::messages::DiscussionMessage::Message(discussion) =
                discussion;
            Ok(json!({
                "__raw__": true,
                "messages": discussion.messages.iter()
                    .map(raw_message_json).collect::<Vec<_>>(),
                "chats": raw_chats_json(client, discussion.chats),
                "users": raw_users_json(client, discussion.users),
            }))
        }
        ("channels", "GetFullChannelRequest") => {
            let value = raw_kw(action, "channel")
                .or_else(|| action.get("args").and_then(|a| a.get(0)));
            let peer_ref = raw_peer(client, session, value).await?;
            let full = client
                .invoke(&f::channels::GetFullChannel {
                    channel: raw_input_channel(&peer_ref),
                })
                .await
                .map_err(err)?;
            let grammers_tl_types::enums::messages::ChatFull::Full(full) = full;
            let full_chat = match &full.full_chat {
                grammers_tl_types::enums::ChatFull::ChannelFull(c) => json!({
                    "id": c.id,
                    "about": c.about,
                    "participants_count": c.participants_count,
                    "admins_count": c.admins_count,
                    "kicked_count": c.kicked_count,
                    "banned_count": c.banned_count,
                    "online_count": c.online_count,
                    "read_inbox_max_id": c.read_inbox_max_id,
                    "read_outbox_max_id": c.read_outbox_max_id,
                    "unread_count": c.unread_count,
                    "pinned_msg_id": c.pinned_msg_id,
                    "linked_chat_id": c.linked_chat_id,
                    "folder_id": c.folder_id,
                    "ttl_period": c.ttl_period,
                    "pts": c.pts,
                    "can_view_participants": c.can_view_participants,
                    "antispam": c.antispam,
                    "participants_hidden": c.participants_hidden,
                    "exported_invite": match &c.exported_invite {
                        Some(grammers_tl_types::enums::ExportedChatInvite::ChatInviteExported(i)) =>
                            json!({"link": i.link, "revoked": i.revoked,
                                   "permanent": i.permanent, "title": i.title}),
                        _ => Json::Null,
                    },
                }),
                grammers_tl_types::enums::ChatFull::Full(c) => json!({
                    "id": c.id,
                    "about": c.about,
                    "pinned_msg_id": c.pinned_msg_id,
                    "participants_count": match &c.participants {
                        grammers_tl_types::enums::ChatParticipants::Participants(p) =>
                            Some(p.participants.len() as i64),
                        _ => None,
                    },
                }),
                _ => json!({}),
            };
            Ok(json!({"__raw__": true,
                      "full_chat": full_chat,
                      "chats": raw_chats_json(client, full.chats),
                      "users": raw_users_json(client, full.users)}))
        }
        ("channels", "JoinChannelRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let result = client.invoke(&f::channels::JoinChannel {
                channel: raw_input_channel(&peer_ref),
            }).await.map_err(err)?;
            Ok(raw_chat_invite_join_json(client, result))
        }
        ("channels", "LeaveChannelRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let updates = client.invoke(&f::channels::LeaveChannel {
                channel: raw_input_channel(&peer_ref),
            }).await.map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("channels", "DeleteChannelRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let updates = client.invoke(&f::channels::DeleteChannel {
                channel: raw_input_channel(&peer_ref),
            }).await.map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("channels", "InviteToChannelRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let users = raw_peer_list(client, session, raw_kw(action, "users")).await?;
            let result = client.invoke(&f::channels::InviteToChannel {
                channel: raw_input_channel(&peer_ref),
                users: users.into_iter().map(Into::into).collect(),
            }).await.map_err(err)?;
            Ok(raw_invited_users_json(client, result))
        }
        ("channels", "EditTitleRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let updates = client.invoke(&f::channels::EditTitle {
                channel: raw_input_channel(&peer_ref),
                title: raw_str(action, "title"),
            }).await.map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("channels", "EditBannedRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let participant = raw_peer(client, session, raw_kw(action, "participant")).await?;
            let updates = client.invoke(&f::channels::EditBanned {
                channel: raw_input_channel(&peer_ref),
                participant: participant.into(),
                banned_rights: raw_banned_rights(raw_kw(action, "banned_rights")),
            }).await.map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("channels", "EditAdminRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let user_ref = raw_peer(client, session, raw_kw(action, "user_id")).await?;
            let updates = client.invoke(&f::channels::EditAdmin {
                channel: raw_input_channel(&peer_ref),
                user_id: user_ref.into(),
                admin_rights: raw_admin_rights(raw_kw(action, "admin_rights")),
                rank: raw_opt_str(action, "rank"),
            }).await.map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("channels", "GetParticipantRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let participant = raw_peer(client, session, raw_kw(action, "participant")).await?;
            let result = client.invoke(&f::channels::GetParticipant {
                channel: raw_input_channel(&peer_ref),
                participant: participant.into(),
            }).await.map_err(err)?;
            let grammers_tl_types::enums::channels::ChannelParticipant::Participant(wrapper) =
                result;
            Ok(json!({
                "__raw__": true,
                "participant": raw_participant_json(&wrapper.participant),
                "chats": raw_chats_json(client, wrapper.chats),
                "users": raw_users_json(client, wrapper.users),
            }))
        }
        ("channels", "GetParticipantsRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let result = client.invoke(&f::channels::GetParticipants {
                channel: raw_input_channel(&peer_ref),
                filter: raw_participants_filter(raw_kw(action, "filter")),
                offset: raw_i32(action, "offset", 0),
                limit: raw_i32(action, "limit", 200),
                hash: raw_i64(action, "hash", 0),
            }).await.map_err(err)?;
            match result {
                grammers_tl_types::enums::channels::ChannelParticipants::Participants(t) => {
                    Ok(json!({
                        "__raw__": true,
                        "count": t.count,
                        "participants": t.participants.iter()
                            .map(raw_participant_json).collect::<Vec<_>>(),
                        "chats": raw_chats_json(client, t.chats),
                        "users": raw_users_json(client, t.users),
                    }))
                }
                grammers_tl_types::enums::channels::ChannelParticipants::NotModified => {
                    Ok(json!({"__raw__": true, "count": 0,
                              "participants": [], "chats": [], "users": [],
                              "not_modified": true}))
                }
            }
        }
        ("contacts", "BlockRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "id")).await?;
            let ok = client.invoke(&f::contacts::Block {
                my_stories_from: raw_bool(action, "my_stories_from", false),
                id: peer_ref.into(),
            }).await.map_err(err)?;
            Ok(json!(ok))
        }
        ("contacts", "UnblockRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "id")).await?;
            let ok = client.invoke(&f::contacts::Unblock {
                my_stories_from: raw_bool(action, "my_stories_from", false),
                id: peer_ref.into(),
            }).await.map_err(err)?;
            Ok(json!(ok))
        }
        ("messages", "ImportChatInviteRequest") => {
            let result = client.invoke(&f::messages::ImportChatInvite {
                hash: raw_invite_hash(action),
            }).await.map_err(err)?;
            Ok(raw_chat_invite_join_json(client, result))
        }
        ("messages", "CheckChatInviteRequest") => {
            let result = client.invoke(&f::messages::CheckChatInvite {
                hash: raw_invite_hash(action),
            }).await.map_err(err)?;
            use grammers_tl_types::enums::ChatInvite as CI;
            Ok(match result {
                CI::Already(t) => json!({
                    "__raw__": true, "__type__": "ChatInviteAlready",
                    "chat": entity_json_peer(&Peer::from_raw(client, t.chat)),
                }),
                CI::Peek(t) => json!({
                    "__raw__": true, "__type__": "ChatInvitePeek",
                    "chat": entity_json_peer(&Peer::from_raw(client, t.chat)),
                    "expires": t.expires,
                }),
                CI::Invite(t) => json!({
                    "__raw__": true, "__type__": "ChatInvite",
                    "title": t.title,
                    "about": t.about,
                    "participants_count": t.participants_count,
                    "channel": t.channel,
                    "broadcast": t.broadcast,
                    "public": t.public,
                    "megagroup": t.megagroup,
                    "request_needed": t.request_needed,
                    "verified": t.verified,
                    "scam": t.scam,
                    "fake": t.fake,
                    "participants": raw_users_json(
                        client, t.participants.unwrap_or_default()),
                }),
            })
        }
        ("messages", "GetHistoryRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let result = client.invoke(&f::messages::GetHistory {
                peer: peer_ref.into(),
                offset_id: raw_i32(action, "offset_id", 0),
                offset_date: raw_i32(action, "offset_date", 0),
                add_offset: raw_i32(action, "add_offset", 0),
                limit: raw_i32(action, "limit", 100),
                max_id: raw_i32(action, "max_id", 0),
                min_id: raw_i32(action, "min_id", 0),
                hash: raw_i64(action, "hash", 0),
            }).await.map_err(err)?;
            Ok(raw_messages_result_json(client, result))
        }
        ("messages", "GetDialogsRequest") => {
            let offset_peer = raw_input_peer_or_empty(
                client, session, raw_kw(action, "offset_peer")).await?;
            let result = client.invoke(&f::messages::GetDialogs {
                exclude_pinned: raw_bool(action, "exclude_pinned", false),
                folder_id: raw_i64_opt(action, "folder_id").map(|i| i as i32),
                offset_date: raw_i32(action, "offset_date", 0),
                offset_id: raw_i32(action, "offset_id", 0),
                offset_peer,
                limit: raw_i32(action, "limit", 100),
                hash: raw_i64(action, "hash", 0),
            }).await.map_err(err)?;
            Ok(raw_dialogs_result_json(client, result))
        }
        ("messages", "GetCommonChatsRequest") => {
            let user_ref = raw_peer(client, session, raw_kw(action, "user_id")).await?;
            let result = client.invoke(&f::messages::GetCommonChats {
                user_id: user_ref.into(),
                max_id: raw_i64(action, "max_id", 0),
                limit: raw_i32(action, "limit", 100),
            }).await.map_err(err)?;
            let (chats, count) = match result {
                grammers_tl_types::enums::messages::Chats::Chats(t) => {
                    let count = t.chats.len() as i32;
                    (t.chats, count)
                }
                grammers_tl_types::enums::messages::Chats::Slice(t) => (t.chats, t.count),
            };
            Ok(json!({
                "__raw__": true,
                "count": count,
                "chats": raw_chats_json(client, chats),
            }))
        }
        ("messages", "GetStickerSetRequest") => {
            let result = client.invoke(&f::messages::GetStickerSet {
                stickerset: raw_input_stickerset(raw_kw(action, "stickerset"))?,
                hash: raw_i32(action, "hash", 0),
            }).await.map_err(err)?;
            let t = match result {
                grammers_tl_types::enums::messages::StickerSet::Set(t) => t,
                grammers_tl_types::enums::messages::StickerSet::NotModified => {
                    return Ok(json!({"__raw__": true, "set": Json::Null,
                                     "packs": [], "documents": [],
                                     "not_modified": true}));
                }
            };
            let set = match &t.set {
                grammers_tl_types::enums::StickerSet::Set(s) => json!({
                    "id": s.id,
                    "access_hash": s.access_hash,
                    "title": s.title,
                    "short_name": s.short_name,
                    "count": s.count,
                    "hash": s.hash,
                    "archived": s.archived,
                    "official": s.official,
                    "masks": s.masks,
                    "emojis": s.emojis,
                    "installed_date": s.installed_date,
                }),
            };
            Ok(json!({
                "__raw__": true,
                "set": set,
                "packs": t.packs.iter().map(|pack| {
                    let grammers_tl_types::enums::StickerPack::Pack(p) = pack;
                    json!({"emoticon": p.emoticon, "documents": p.documents})
                }).collect::<Vec<_>>(),
                "documents": t.documents.iter()
                    .map(raw_document_json).collect::<Vec<_>>(),
            }))
        }
        ("messages", "GetCustomEmojiDocumentsRequest") => {
            let documents = client.invoke(&f::messages::GetCustomEmojiDocuments {
                document_id: raw_int_list(raw_kw(action, "document_id")),
            }).await.map_err(err)?;
            Ok(json!({
                "__raw__": true,
                "documents": documents.iter()
                    .map(raw_document_json).collect::<Vec<_>>(),
            }))
        }
        ("messages", "SendReactionRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let updates = client.invoke(&f::messages::SendReaction {
                big: raw_bool(action, "big", false),
                add_to_recent: raw_bool(action, "add_to_recent", false),
                peer: peer_ref.into(),
                msg_id: raw_i32(action, "msg_id", 0),
                reaction: raw_reactions(raw_kw(action, "reaction")),
            }).await.map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "DeleteMessagesRequest") => {
            let affected = client.invoke(&f::messages::DeleteMessages {
                revoke: raw_bool(action, "revoke", true),
                id: raw_int_list(raw_kw(action, "id"))
                    .into_iter().map(|i| i as i32).collect(),
            }).await.map_err(err)?;
            Ok(raw_affected_messages_json(affected))
        }
        ("messages", "DeleteHistoryRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let affected = client.invoke(&f::messages::DeleteHistory {
                just_clear: raw_bool(action, "just_clear", false),
                revoke: raw_bool(action, "revoke", false),
                peer: peer_ref.into(),
                max_id: raw_i32(action, "max_id", 0),
                min_date: raw_i64_opt(action, "min_date").map(|i| i as i32),
                max_date: raw_i64_opt(action, "max_date").map(|i| i as i32),
            }).await.map_err(err)?;
            Ok(raw_affected_history_json(affected))
        }
        ("messages", "UnpinAllMessagesRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let affected = client.invoke(&f::messages::UnpinAllMessages {
                peer: peer_ref.into(),
                top_msg_id: raw_i64_opt(action, "top_msg_id")
                    .filter(|i| *i != 0).map(|i| i as i32),
                saved_peer_id: None,
            }).await.map_err(err)?;
            Ok(raw_affected_history_json(affected))
        }
        ("messages", "UpdatePinnedMessageRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let updates = client.invoke(&f::messages::UpdatePinnedMessage {
                silent: raw_bool(action, "silent", false),
                unpin: raw_bool(action, "unpin", false),
                pm_oneside: raw_bool(action, "pm_oneside", false),
                peer: peer_ref.into(),
                id: raw_i32(action, "id", 0),
            }).await.map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "ForwardMessagesRequest") => {
            let from_ref = raw_peer(client, session, raw_kw(action, "from_peer")).await?;
            let to_ref = raw_peer(client, session, raw_kw(action, "to_peer")).await?;
            let ids: Vec<i32> = raw_int_list(raw_kw(action, "id"))
                .into_iter().map(|i| i as i32).collect();
            let mut random_ids = raw_int_list(raw_kw(action, "random_id"));
            while random_ids.len() < ids.len() {
                random_ids.push(random_id());
            }
            random_ids.truncate(ids.len());
            let send_as = match raw_kw(action, "send_as").filter(|v| !v.is_null()) {
                Some(value) => Some(raw_peer(client, session, Some(value)).await?.into()),
                None => None,
            };
            let reply_to = match raw_kw(action, "reply_to").filter(|v| !v.is_null()) {
                Some(value) => {
                    let msg_id = raw_field_i64(value, "reply_to_msg_id")
                        .or_else(|| value.as_i64())
                        .unwrap_or(0) as i32;
                    if msg_id == 0 {
                        None
                    } else {
                        Some(grammers_tl_types::enums::InputReplyTo::Message(
                            grammers_tl_types::types::InputReplyToMessage {
                                reply_to_msg_id: msg_id,
                                top_msg_id: raw_field_i64(value, "reply_to_top_id")
                                    .map(|i| i as i32),
                                reply_to_peer_id: None,
                                quote_text: raw_field_str(value, "quote_text")
                                    .map(str::to_string),
                                quote_entities: None,
                                quote_offset: raw_field_i64(value, "quote_offset")
                                    .map(|i| i as i32),
                                monoforum_peer_id: None,
                                todo_item_id: None,
                                poll_option: None,
                                quote_rich: None,
                            },
                        ))
                    }
                }
                None => None,
            };
            let updates = client.invoke(&f::messages::ForwardMessages {
                silent: raw_bool(action, "silent", false),
                background: raw_bool(action, "background", false),
                with_my_score: raw_bool(action, "with_my_score", false),
                drop_author: raw_bool(action, "drop_author", false),
                drop_media_captions: raw_bool(action, "drop_media_captions", false),
                noforwards: raw_bool(action, "noforwards", false),
                allow_paid_floodskip: false,
                from_ephemeral: false,
                from_peer: from_ref.into(),
                id: ids,
                random_id: random_ids,
                to_peer: to_ref.into(),
                top_msg_id: raw_i64_opt(action, "top_msg_id")
                    .filter(|i| *i != 0).map(|i| i as i32),
                reply_to,
                schedule_date: raw_i64_opt(action, "schedule_date")
                    .filter(|i| *i != 0).map(|i| i as i32),
                schedule_repeat_period: None,
                send_as,
                quick_reply_shortcut: None,
                effect: None,
                video_timestamp: None,
                allow_paid_stars: None,
                suggested_post: None,
            }).await.map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "ReadHistoryRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let affected = client.invoke(&f::messages::ReadHistory {
                peer: peer_ref.into(),
                max_id: raw_i32(action, "max_id", 0),
            }).await.map_err(err)?;
            Ok(raw_affected_messages_json(affected))
        }
        ("users", "GetSavedMusicRequest") => {
            let user_ref = raw_peer(client, session,
                raw_kw(action, "id")).await?;
            let user: grammers_tl_types::enums::InputUser =
                user_ref.into();
            let result = client.invoke(&f::users::GetSavedMusic {
                id: user,
                offset: raw_i32(action, "offset", 0),
                limit: raw_i32(action, "limit", 100),
                hash: raw_i64(action, "hash", 0),
            }).await.map_err(err)?;
            Ok(match result {
                grammers_tl_types::enums::users::SavedMusic::Music(t) =>
                    json!({
                        "__raw__": true,
                        "count": t.count,
                        "documents": t.documents.iter()
                            .map(raw_document_json).collect::<Vec<_>>(),
                    }),
                grammers_tl_types::enums::users::SavedMusic::NotModified(t) =>
                    json!({"__raw__": true, "count": t.count,
                           "documents": []}),
            })
        }
        ("users", "GetFullUserRequest") => {
            let user_ref = raw_peer(client, session, raw_kw(action, "id")).await?;
            let result = client.invoke(&f::users::GetFullUser {
                id: user_ref.into(),
            }).await.map_err(err)?;
            let grammers_tl_types::enums::users::UserFull::Full(t) = result;
            let full_user = match &t.full_user {
                grammers_tl_types::enums::UserFull::Full(u) => json!({
                    "id": u.id,
                    "about": u.about,
                    "blocked": u.blocked,
                    "common_chats_count": u.common_chats_count,
                    "pinned_msg_id": u.pinned_msg_id,
                    "folder_id": u.folder_id,
                    "ttl_period": u.ttl_period,
                    "phone_calls_available": u.phone_calls_available,
                    "phone_calls_private": u.phone_calls_private,
                    "can_pin_message": u.can_pin_message,
                    "has_scheduled": u.has_scheduled,
                    "video_calls_available": u.video_calls_available,
                    "voice_messages_forbidden": u.voice_messages_forbidden,
                    "personal_channel_id": u.personal_channel_id,
                    "personal_channel_message": u.personal_channel_message,
                }),
            };
            Ok(json!({
                "__raw__": true,
                "full_user": full_user,
                "chats": raw_chats_json(client, t.chats),
                "users": raw_users_json(client, t.users),
            }))
        }
        ("users", "GetUsersRequest") => {
            let users = raw_peer_list(client, session, raw_kw(action, "id")).await?;
            let result = client.invoke(&f::users::GetUsers {
                id: users.into_iter().map(Into::into).collect(),
            }).await.map_err(err)?;
            // Telethon returns list[User]; _raw_result maps the
            // entity dicts back to Entity objects.
            Ok(Json::Array(raw_users_json(client, result)))
        }
        ("account", "UpdateProfileRequest") => {
            let user = client
                .invoke(&f::account::UpdateProfile {
                    first_name: raw_opt_str(action, "first_name"),
                    last_name: raw_opt_str(action, "last_name"),
                    about: raw_opt_str(action, "about"),
                })
                .await
                .map_err(err)?;
            Ok(json!({"__raw__": true,
                      "user": entity_json_peer(&Peer::User(grammers_client::peer::User::from_raw(client, user)))}))
        }
        ("account", "UpdateNotifySettingsRequest") => {
            let ok = client
                .invoke(&f::account::UpdateNotifySettings {
                    peer: raw_notify_peer(client, session, raw_kw(action, "peer")).await?,
                    settings: raw_notify_settings(raw_kw(action, "settings")),
                })
                .await
                .map_err(err)?;
            Ok(json!(ok))
        }
        ("account", "ResetNotifySettingsRequest") => {
            let ok = client
                .invoke(&f::account::ResetNotifySettings {})
                .await
                .map_err(err)?;
            Ok(json!(ok))
        }
        ("account", "GetNotifySettingsRequest") => {
            let settings = client
                .invoke(&f::account::GetNotifySettings {
                    peer: raw_notify_peer(client, session, raw_kw(action, "peer")).await?,
                })
                .await
                .map_err(err)?;
            let mut out = notify_settings_json(&settings);
            if let Some(obj) = out.as_object_mut() {
                obj.insert("__raw__".into(), json!(true));
            }
            Ok(out)
        }
        ("channels", "EditPhotoRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let updates = client
                .invoke(&f::channels::EditPhoto {
                    channel: raw_input_channel(&peer_ref),
                    photo: raw_chat_photo(client, ctx, raw_kw(action, "photo")).await?,
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("channels", "ToggleAntiSpamRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let updates = client
                .invoke(&f::channels::ToggleAntiSpam {
                    channel: raw_input_channel(&peer_ref),
                    enabled: raw_bool(action, "enabled", false),
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("channels", "DeleteHistoryRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "channel")).await?;
            let updates = client
                .invoke(&f::channels::DeleteHistory {
                    for_everyone: raw_bool(action, "for_everyone", false),
                    channel: raw_input_channel(&peer_ref),
                    max_id: raw_i32(action, "max_id", 0),
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("contacts", "DeleteContactsRequest") => {
            let users = raw_peer_list(client, session, raw_kw(action, "id")).await?;
            let updates = client
                .invoke(&f::contacts::DeleteContacts {
                    id: users.into_iter().map(Into::into).collect(),
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("contacts", "GetBlockedRequest") => {
            let blocked = client
                .invoke(&f::contacts::GetBlocked {
                    my_stories_from: raw_bool(action, "my_stories_from", false),
                    offset: raw_i32(action, "offset", 0),
                    limit: raw_i32(action, "limit", 100),
                })
                .await
                .map_err(err)?;
            let (count, list, chats, users) = match blocked {
                grammers_tl_types::enums::contacts::Blocked::Blocked(t) => {
                    (None, t.blocked, t.chats, t.users)
                }
                grammers_tl_types::enums::contacts::Blocked::Slice(t) => {
                    (Some(t.count), t.blocked, t.chats, t.users)
                }
            };
            Ok(json!({
                "__raw__": true,
                "count": count.unwrap_or(list.len() as i32),
                "blocked": list.iter().map(|b| {
                    let grammers_tl_types::enums::PeerBlocked::Blocked(b) = b;
                    json!({
                        "peer_id": raw_peer_json(&b.peer_id),
                        "date": b.date,
                    })
                }).collect::<Vec<_>>(),
                "chats": raw_chats_json(client, chats),
                "users": raw_users_json(client, users),
            }))
        }
        ("folders", "EditPeerFoldersRequest") => {
            let mut folder_peers = Vec::new();
            if let Some(Json::Array(items)) = raw_kw(action, "folder_peers") {
                for item in items {
                    let peer_ref =
                        raw_peer(client, session, raw_field(Some(item), "peer")).await?;
                    folder_peers.push(
                        grammers_tl_types::enums::InputFolderPeer::Peer(
                            grammers_tl_types::types::InputFolderPeer {
                                peer: peer_ref.into(),
                                folder_id: raw_field_i64(item, "folder_id")
                                    .unwrap_or(0) as i32,
                            },
                        ),
                    );
                }
            }
            let updates = client
                .invoke(&f::folders::EditPeerFolders { folder_peers })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "CreateChatRequest") => {
            let users = raw_peer_list(client, session, raw_kw(action, "users")).await?;
            let invited = client
                .invoke(&f::messages::CreateChat {
                    users: users.into_iter().map(Into::into).collect(),
                    title: raw_str(action, "title"),
                    ttl_period: raw_i32_opt(action, "ttl_period"),
                })
                .await
                .map_err(err)?;
            Ok(raw_invited_users_json(client, invited))
        }
        ("messages", "AddChatUserRequest") => {
            let user_ref = raw_peer(client, session, raw_kw(action, "user_id")).await?;
            let invited = client
                .invoke(&f::messages::AddChatUser {
                    chat_id: raw_i64(action, "chat_id", 0).abs(),
                    user_id: user_ref.into(),
                    fwd_limit: raw_i32(action, "fwd_limit", 0),
                })
                .await
                .map_err(err)?;
            Ok(raw_invited_users_json(client, invited))
        }
        ("messages", "DeleteChatUserRequest") => {
            let user_ref = raw_peer(client, session, raw_kw(action, "user_id")).await?;
            let updates = client
                .invoke(&f::messages::DeleteChatUser {
                    revoke_history: raw_bool(action, "revoke_history", false),
                    chat_id: raw_i64(action, "chat_id", 0).abs(),
                    user_id: user_ref.into(),
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "ExportChatInviteRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let invite = client
                .invoke(&f::messages::ExportChatInvite {
                    legacy_revoke_permanent: raw_bool(
                        action, "legacy_revoke_permanent", false),
                    request_needed: raw_bool(action, "request_needed", false),
                    peer: peer_ref.into(),
                    expire_date: raw_i32_opt(action, "expire_date"),
                    usage_limit: raw_i32_opt(action, "usage_limit"),
                    title: raw_opt_str(action, "title").filter(|s| !s.is_empty()),
                    subscription_pricing: None,
                })
                .await
                .map_err(err)?;
            Ok(exported_invite_json(&invite))
        }
        ("messages", "GetFullChatRequest") => {
            let full = client
                .invoke(&f::messages::GetFullChat {
                    chat_id: raw_i64(action, "chat_id", 0).abs(),
                })
                .await
                .map_err(err)?;
            let grammers_tl_types::enums::messages::ChatFull::Full(full) = full;
            Ok(json!({
                "__raw__": true,
                "full_chat": full_chat_json(&full.full_chat),
                "chats": raw_chats_json(client, full.chats),
                "users": raw_users_json(client, full.users),
            }))
        }
        ("messages", "SendMessageRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let send_as = match raw_kw(action, "send_as") {
                Some(value) if !value.is_null() => {
                    Some(raw_peer(client, session, Some(value)).await?.into())
                }
                _ => None,
            };
            let random = raw_i64(action, "random_id", 0);
            let updates = client
                .invoke(&f::messages::SendMessage {
                    no_webpage: raw_bool(action, "no_webpage", false),
                    silent: raw_bool(action, "silent", false),
                    background: raw_bool(action, "background", false),
                    clear_draft: raw_bool(action, "clear_draft", false),
                    noforwards: raw_bool(action, "noforwards", false),
                    update_stickersets_order: raw_bool(
                        action, "update_stickersets_order", false),
                    invert_media: raw_bool(action, "invert_media", false),
                    allow_paid_floodskip: raw_bool(
                        action, "allow_paid_floodskip", false),
                    peer: peer_ref.into(),
                    reply_to: raw_reply_to(
                        client, session, raw_kw(action, "reply_to")).await?,
                    message: raw_str(action, "message"),
                    random_id: if random == 0 { random_id() } else { random },
                    reply_markup: raw_reply_markup(raw_kw(action, "reply_markup"))?,
                    entities: raw_entities(raw_kw(action, "entities")),
                    schedule_date: raw_i32_opt(action, "schedule_date"),
                    schedule_repeat_period: raw_i32_opt(
                        action, "schedule_repeat_period"),
                    send_as,
                    quick_reply_shortcut: raw_quick_reply_shortcut(
                        raw_kw(action, "quick_reply_shortcut")),
                    effect: raw_i64_opt(action, "effect"),
                    allow_paid_stars: raw_i64_opt(action, "allow_paid_stars"),
                    suggested_post: None,
                    rich_message: raw_rich_message(raw_kw(action, "rich_message"))?,
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "SendMediaRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let send_as = match raw_kw(action, "send_as") {
                Some(value) if !value.is_null() => {
                    Some(raw_peer(client, session, Some(value)).await?.into())
                }
                _ => None,
            };
            let random = raw_i64(action, "random_id", 0);
            let updates = client
                .invoke(&f::messages::SendMedia {
                    silent: raw_bool(action, "silent", false),
                    background: raw_bool(action, "background", false),
                    clear_draft: raw_bool(action, "clear_draft", false),
                    noforwards: raw_bool(action, "noforwards", false),
                    update_stickersets_order: raw_bool(
                        action, "update_stickersets_order", false),
                    invert_media: raw_bool(action, "invert_media", false),
                    allow_paid_floodskip: raw_bool(
                        action, "allow_paid_floodskip", false),
                    peer: peer_ref.into(),
                    reply_to: raw_reply_to(
                        client, session, raw_kw(action, "reply_to")).await?,
                    media: raw_input_media(
                        client, ctx, raw_kw(action, "media")).await?,
                    message: raw_str(action, "message"),
                    random_id: if random == 0 { random_id() } else { random },
                    reply_markup: raw_reply_markup(raw_kw(action, "reply_markup"))?,
                    entities: raw_entities(raw_kw(action, "entities")),
                    schedule_date: raw_i32_opt(action, "schedule_date"),
                    schedule_repeat_period: raw_i32_opt(
                        action, "schedule_repeat_period"),
                    send_as,
                    quick_reply_shortcut: raw_quick_reply_shortcut(
                        raw_kw(action, "quick_reply_shortcut")),
                    effect: raw_i64_opt(action, "effect"),
                    allow_paid_stars: raw_i64_opt(action, "allow_paid_stars"),
                    suggested_post: None,
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "UploadMediaRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let media = client
                .invoke(&f::messages::UploadMedia {
                    business_connection_id: raw_opt_str(
                        action, "business_connection_id"),
                    peer: peer_ref.into(),
                    media: raw_input_media(
                        client, ctx, raw_kw(action, "media")).await?,
                })
                .await
                .map_err(err)?;
            let mut out = raw_media_json(&media);
            if let Some(obj) = out.as_object_mut() {
                obj.insert("__raw__".into(), json!(true));
            }
            Ok(out)
        }
        ("messages", "EditMessageRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let media = match raw_kw(action, "media") {
                Some(value) if !value.is_null() => {
                    Some(raw_input_media(client, ctx, Some(value)).await?)
                }
                _ => None,
            };
            let updates = client
                .invoke(&f::messages::EditMessage {
                    no_webpage: raw_bool(action, "no_webpage", false),
                    invert_media: raw_bool(action, "invert_media", false),
                    peer: peer_ref.into(),
                    id: raw_i32(action, "id", 0),
                    message: raw_opt_str(action, "message"),
                    media,
                    reply_markup: raw_reply_markup(raw_kw(action, "reply_markup"))?,
                    entities: raw_entities(raw_kw(action, "entities")),
                    schedule_date: raw_i32_opt(action, "schedule_date"),
                    schedule_repeat_period: raw_i32_opt(
                        action, "schedule_repeat_period"),
                    quick_reply_shortcut_id: raw_i32_opt(
                        action, "quick_reply_shortcut_id"),
                    rich_message: raw_rich_message(raw_kw(action, "rich_message"))?,
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "SetHistoryTTLRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let updates = client
                .invoke(&f::messages::SetHistoryTtl {
                    peer: peer_ref.into(),
                    period: raw_i32(action, "period", 0),
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "CreateForumTopicRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let send_as = match raw_kw(action, "send_as") {
                Some(value) if !value.is_null() => {
                    Some(raw_peer(client, session, Some(value)).await?.into())
                }
                _ => None,
            };
            let random = raw_i64(action, "random_id", 0);
            let updates = client
                .invoke(&f::messages::CreateForumTopic {
                    title_missing: raw_bool(action, "title_missing", false),
                    peer: peer_ref.into(),
                    title: raw_str(action, "title"),
                    icon_color: raw_i32_opt(action, "icon_color"),
                    icon_emoji_id: raw_i64_opt(action, "icon_emoji_id"),
                    random_id: if random == 0 { random_id() } else { random },
                    send_as,
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "EditForumTopicRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let updates = client
                .invoke(&f::messages::EditForumTopic {
                    peer: peer_ref.into(),
                    topic_id: raw_i32(action, "topic_id", 0),
                    title: raw_opt_str(action, "title"),
                    icon_emoji_id: raw_i64_opt(action, "icon_emoji_id"),
                    closed: raw_kw(action, "closed").and_then(Json::as_bool),
                    hidden: raw_kw(action, "hidden").and_then(Json::as_bool),
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "GetForumTopicsRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let result = client
                .invoke(&f::messages::GetForumTopics {
                    peer: peer_ref.into(),
                    q: raw_opt_str(action, "q").filter(|s| !s.is_empty()),
                    offset_date: raw_i32(action, "offset_date", 0),
                    offset_id: raw_i32(action, "offset_id", 0),
                    offset_topic: raw_i32(action, "offset_topic", 0),
                    limit: raw_i32(action, "limit", 100),
                })
                .await
                .map_err(err)?;
            Ok(forum_topics_json(client, result))
        }
        ("messages", "GetForumTopicsByIDRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let result = client
                .invoke(&f::messages::GetForumTopicsById {
                    peer: peer_ref.into(),
                    topics: raw_int_list(raw_kw(action, "topics")).into_iter().map(|i| i as i32).collect(),
                })
                .await
                .map_err(err)?;
            Ok(forum_topics_json(client, result))
        }
        ("messages", "EditChatTitleRequest") => {
            let updates = client
                .invoke(&f::messages::EditChatTitle {
                    chat_id: raw_i64(action, "chat_id", 0).abs(),
                    title: raw_str(action, "title"),
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "EditChatAboutRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let ok = client
                .invoke(&f::messages::EditChatAbout {
                    peer: peer_ref.into(),
                    about: raw_str(action, "about"),
                })
                .await
                .map_err(err)?;
            Ok(json!(ok))
        }
        ("messages", "EditChatAdminRequest") => {
            let user_ref = raw_peer(client, session, raw_kw(action, "user_id")).await?;
            let ok = client
                .invoke(&f::messages::EditChatAdmin {
                    chat_id: raw_i64(action, "chat_id", 0).abs(),
                    user_id: user_ref.into(),
                    is_admin: raw_bool(action, "is_admin", false),
                })
                .await
                .map_err(err)?;
            Ok(json!(ok))
        }
        ("messages", "EditChatPhotoRequest") => {
            let updates = client
                .invoke(&f::messages::EditChatPhoto {
                    chat_id: raw_i64(action, "chat_id", 0).abs(),
                    photo: raw_chat_photo(client, ctx, raw_kw(action, "photo")).await?,
                })
                .await
                .map_err(err)?;
            Ok(updates_json(client, updates))
        }
        ("messages", "GetBotCallbackAnswerRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let answer = client
                .invoke(&f::messages::GetBotCallbackAnswer {
                    game: raw_bool(action, "game", false),
                    peer: peer_ref.into(),
                    msg_id: raw_i32(action, "msg_id", 0),
                    data: raw_bytes_value(raw_kw(action, "data")).or_else(|| {
                        raw_kw(action, "data")
                            .and_then(Json::as_str)
                            .map(|s| s.as_bytes().to_vec())
                    }),
                    password: None,
                })
                .await
                .map_err(err)?;
            let grammers_tl_types::enums::messages::BotCallbackAnswer::Answer(answer) =
                answer;
            Ok(json!({
                "__raw__": true,
                "alert": answer.alert,
                "has_url": answer.has_url,
                "native_ui": answer.native_ui,
                "message": answer.message,
                "url": answer.url,
                "cache_time": answer.cache_time,
            }))
        }
        ("messages", "SetBotCallbackAnswerRequest") => {
            // Bot-only method: run it on the inline bot client,
            // never on the user account (BOT_METHOD_INVALID).
            let Some(bot) = inline::mtproto_bot_client() else {
                return Err(
                    "RCUB_RAW_BOT_UNAVAILABLE: SetBotCallbackAnswer needs the inline bot"
                        .into(),
                );
            };
            let ok = bot
                .invoke(&f::messages::SetBotCallbackAnswer {
                    alert: raw_bool(action, "alert", false),
                    query_id: raw_i64(action, "query_id", 0),
                    message: raw_opt_str(action, "message"),
                    url: raw_opt_str(action, "url"),
                    cache_time: raw_i32(action, "cache_time", 0),
                })
                .await
                .map_err(err)?;
            Ok(json!(ok))
        }
        ("messages", "EditInlineBotMessageRequest") => {
            let Some(bot) = inline::mtproto_bot_client() else {
                return Err(
                    "RCUB_RAW_BOT_UNAVAILABLE: EditInlineBotMessage needs the inline bot"
                        .into(),
                );
            };
            let id_value = raw_kw(action, "id");
            let id = if let Some(text) = id_value.and_then(Json::as_str) {
                inline::InlineMessageId::parse(text)
                    .ok_or_else(|| format!("bad inline_message_id {text:?}"))?
                    .to_tl()
                    .map_err(|e| e.to_string())?
            } else {
                match raw_stub(id_value) {
                    Some("InputBotInlineMessageID64") => {
                        grammers_tl_types::enums::InputBotInlineMessageId::Id64(
                            grammers_tl_types::types::InputBotInlineMessageId64 {
                                dc_id: raw_field_i64_opt(id_value, "dc_id").unwrap_or(0)
                                    as i32,
                                owner_id: raw_field_i64_opt(id_value, "owner_id")
                                    .unwrap_or(0),
                                id: raw_field_i64_opt(id_value, "id").unwrap_or(0) as i32,
                                access_hash: raw_field_i64_opt(id_value, "access_hash")
                                    .unwrap_or(0),
                            },
                        )
                    }
                    _ => grammers_tl_types::enums::InputBotInlineMessageId::Id(
                        grammers_tl_types::types::InputBotInlineMessageId {
                            dc_id: raw_field_i64_opt(id_value, "dc_id").unwrap_or(0)
                                as i32,
                            id: raw_field_i64_opt(id_value, "id").unwrap_or(0),
                            access_hash: raw_field_i64_opt(id_value, "access_hash")
                                .unwrap_or(0),
                        },
                    ),
                }
            };
            let media = match raw_kw(action, "media") {
                Some(value) if !value.is_null() => {
                    Some(raw_input_media(&bot, ctx, Some(value)).await?)
                }
                _ => None,
            };
            let ok = bot
                .invoke(&f::messages::EditInlineBotMessage {
                    no_webpage: raw_bool(action, "no_webpage", false),
                    invert_media: raw_bool(action, "invert_media", false),
                    id,
                    message: raw_opt_str(action, "message"),
                    media,
                    reply_markup: raw_reply_markup(raw_kw(action, "reply_markup"))?,
                    entities: raw_entities(raw_kw(action, "entities")),
                    rich_message: raw_rich_message(raw_kw(action, "rich_message"))?,
                })
                .await
                .map_err(err)?;
            Ok(json!(ok))
        }
        ("messages", "ToggleDialogPinRequest") => {
            let peer_value = raw_kw(action, "peer");
            let peer = if matches!(
                raw_stub(peer_value),
                Some("InputDialogPeerFolder")
            ) {
                grammers_tl_types::enums::InputDialogPeer::Folder(
                    grammers_tl_types::types::InputDialogPeerFolder {
                        folder_id: raw_field_i64_opt(peer_value, "folder_id")
                            .unwrap_or(0) as i32,
                    },
                )
            } else {
                let inner = if matches!(
                    raw_stub(peer_value),
                    Some("InputDialogPeer")
                ) {
                    raw_field(peer_value, "peer")
                } else {
                    peer_value
                };
                grammers_tl_types::enums::InputDialogPeer::Peer(
                    grammers_tl_types::types::InputDialogPeer {
                        peer: raw_peer(client, session, inner).await?.into(),
                    },
                )
            };
            let ok = client
                .invoke(&f::messages::ToggleDialogPin {
                    pinned: raw_bool(action, "pinned", false),
                    peer,
                })
                .await
                .map_err(err)?;
            Ok(json!(ok))
        }
        ("messages", "GetMessagesViewsRequest") => {
            let peer_ref = raw_peer(client, session, raw_kw(action, "peer")).await?;
            let result = client
                .invoke(&f::messages::GetMessagesViews {
                    peer: peer_ref.into(),
                    id: raw_int_list(raw_kw(action, "id")).into_iter().map(|i| i as i32).collect(),
                    increment: raw_bool(action, "increment", false),
                })
                .await
                .map_err(err)?;
            let grammers_tl_types::enums::messages::MessageViews::Views(result) = result;
            Ok(json!({
                "__raw__": true,
                "views": result.views.iter().map(|v| {
                    let grammers_tl_types::enums::MessageViews::Views(v) = v;
                    json!({
                        "views": v.views,
                        "forwards": v.forwards,
                    })
                }).collect::<Vec<_>>(),
                "chats": raw_chats_json(client, result.chats),
                "users": raw_users_json(client, result.users),
            }))
        }
        ("photos", "UploadProfilePhotoRequest") => {
            let bot = match raw_kw(action, "bot") {
                Some(value) if !value.is_null() => {
                    Some(raw_peer(client, session, Some(value)).await?.into())
                }
                _ => None,
            };
            let result = client
                .invoke(&f::photos::UploadProfilePhoto {
                    fallback: raw_bool(action, "fallback", false),
                    bot,
                    file: match raw_kw(action, "file") {
                        Some(value) if !value.is_null() => {
                            Some(raw_input_file(client, ctx, Some(value)).await?)
                        }
                        _ => None,
                    },
                    video: match raw_kw(action, "video") {
                        Some(value) if !value.is_null() => {
                            Some(raw_input_file(client, ctx, Some(value)).await?)
                        }
                        _ => None,
                    },
                    video_start_ts: raw_kw(action, "video_start_ts")
                        .and_then(Json::as_f64),
                    video_emoji_markup: None,
                })
                .await
                .map_err(err)?;
            let grammers_tl_types::enums::photos::Photo::Photo(result) = result;
            Ok(json!({
                "__raw__": true,
                "photo": raw_photo_json(&result.photo),
                "users": raw_users_json(client, result.users),
            }))
        }
        ("photos", "DeletePhotosRequest") => {
            let mut ids = Vec::new();
            match raw_kw(action, "id") {
                Some(Json::Array(items)) => {
                    for item in items {
                        ids.push(raw_input_photo(Some(item)));
                    }
                }
                Some(single) => ids.push(raw_input_photo(Some(single))),
                None => {}
            }
            let deleted = client
                .invoke(&f::photos::DeletePhotos { id: ids })
                .await
                .map_err(err)?;
            Ok(json!(deleted))
        }
        ("photos", "GetUserPhotosRequest") => {
            let user_ref = raw_peer(client, session, raw_kw(action, "user_id")).await?;
            let result = client
                .invoke(&f::photos::GetUserPhotos {
                    user_id: user_ref.into(),
                    offset: raw_i32(action, "offset", 0),
                    max_id: raw_i64(action, "max_id", 0),
                    limit: raw_i32(action, "limit", 100),
                })
                .await
                .map_err(err)?;
            let (count, photos, users) = match result {
                grammers_tl_types::enums::photos::Photos::Photos(t) => {
                    (t.photos.len() as i32, t.photos, t.users)
                }
                grammers_tl_types::enums::photos::Photos::Slice(t) => {
                    (t.count, t.photos, t.users)
                }
            };
            Ok(json!({
                "__raw__": true,
                "count": count,
                "photos": photos.iter().map(raw_photo_json).collect::<Vec<_>>(),
                "users": raw_users_json(client, users),
            }))
        }
        ("help", "GetConfigRequest") => {
            let config = client
                .invoke(&f::help::GetConfig {})
                .await
                .map_err(err)?;
            let grammers_tl_types::enums::Config::Config(config) = config;
            Ok(json!({
                "__raw__": true,
                "__type__": "Config",
                "date": config.date,
                "expires": config.expires,
                "test_mode": config.test_mode,
                "this_dc": config.this_dc,
                "dc_options": config.dc_options.iter().map(|option| {
                    let grammers_tl_types::enums::DcOption::Option(option) = option;
                    json!({
                        "id": option.id,
                        "ip_address": option.ip_address,
                        "port": option.port,
                        "ipv6": option.ipv6,
                        "media_only": option.media_only,
                        "cdn": option.cdn,
                        "static": option.r#static,
                    })
                }).collect::<Vec<_>>(),
                "chat_size_max": config.chat_size_max,
                "megagroup_size_max": config.megagroup_size_max,
                "forwarded_count_max": config.forwarded_count_max,
                "caption_length_max": config.caption_length_max,
                "message_length_max": config.message_length_max,
                "webfile_dc_id": config.webfile_dc_id,
                "me_url_prefix": config.me_url_prefix,
                "gif_search_username": config.gif_search_username,
                "venue_search_username": config.venue_search_username,
                "img_search_username": config.img_search_username,
            }))
        }
        ("functions", "PingRequest") => {
            let ping_id = raw_i64(action, "ping_id", 0);
            let pong = client
                .invoke(&grammers_tl_types::functions::Ping { ping_id })
                .await
                .map_err(err)?;
            let grammers_tl_types::enums::Pong::Pong(pong) = pong;
            Ok(json!({
                "__raw__": true,
                "__type__": "Pong",
                "msg_id": pong.msg_id,
                "ping_id": pong.ping_id,
            }))
        }
        _ => Err(format!("RCUB_UNSUPPORTED_RAW: {module}.{request}")),
    }
}

/// Render module outputs in the command chat: edit in place when the
/// module edited the command message, otherwise send (forms included).

// ---------------------------------------------------------------------------
// Form rendering through InlineShared: the form is registered in the
// shared store (ttl/allow/media), then sent into the chat as an inline
// bot result (GetInlineBotResults + SendInlineBotResult), so buttons
// come back as Bot API callbacks with the form id. Without a bot the
// fallback is a plain userbot message with rich button rows.
// ---------------------------------------------------------------------------

fn allow_from_form(form: &Json, owner_id: i64) -> inline::AllowUser {
    match form.get("allow_user") {
        Some(Json::String(s)) if s == "all" => inline::AllowUser::all(),
        Some(Json::Array(ids)) => {
            let list: Vec<i64> = ids.iter().filter_map(Json::as_i64).collect();
            if list.is_empty() {
                inline::AllowUser::only(owner_id)
            } else {
                inline::AllowUser::list(list)
            }
        }
        Some(Json::Number(n)) => inline::AllowUser::only(n.as_i64().unwrap_or(owner_id)),
        _ => inline::AllowUser::only(owner_id),
    }
}

fn system_buttons(rows: Vec<Vec<(String, String, String)>>) -> Vec<Vec<pymodules::PyButton>> {
    rows.into_iter().map(|row| {
        row.into_iter().map(|(text, data, style)| pymodules::PyButton {
            text,
            data: Some(data),
            url: None,
            switch_inline: None,
            copy_text: None,
            style: if style.is_empty() { None } else { Some(style) },
            icon: None,
            kind: None,
            same_peer: false,
            align: None,
            web_app_url: None,
            request_title: None,
            quiz: false,
            live_period: None,
            resize: None,
            selective: None,
            extra: Json::Null,
        }).collect()
    }).collect()
}

async fn bot_username(st: &State) -> Option<String> {
    // Shared is filled from getMe at poll start; the ctx cache comes
    // from config and can be stale after set_inline_token.
    if let Some(name) = st.inline_shared.bot_username() {
        return Some(name);
    }
    st.ctx.bot_username.lock().await.clone()
}

/// Register + send a form into a chat. Returns true when the inline
/// bot path delivered it, false on the plain-message fallback.
async fn send_form(
    client: &Client,
    st: &State,
    chat_id: i64,
    session: inline::FormSession,
    reply: Option<ReplySpec>,
    silent: bool,
    auto_send: bool,
) -> bool {
    send_form_id(client, st, chat_id, session, reply, silent, auto_send).await.0
}

/// Like send_form, also returns the registered form id (terminal
/// streaming waits on its inline_message_id to edit the form).
async fn send_form_id(
    client: &Client,
    st: &State,
    chat_id: i64,
    mut session: inline::FormSession,
    reply: Option<ReplySpec>,
    silent: bool,
    auto_send: bool,
) -> (bool, String) {
    session.chat_id = Some(chat_id);
    let form_id = st.inline_shared.forms.create(session.clone());
    if !auto_send {
        return (true, form_id);
    }
    if let Some(bot_name) = bot_username(st).await {
        // Right after .restart polling may not be up yet; wait for
        // the first successful getUpdates (up to 20 s) instead of
        // burning the 5 form retries and dropping to plain fallback.
        if !st.inline_shared.poll_ready() {
            for _ in 0..80 {
                if st.inline_shared.poll_ready() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            if !st.inline_shared.poll_ready() {
                eprintln!(
                    " [inline] form {form_id}: getUpdates polling not ready after 20s (409/other poller?); trying anyway"
                );
            }
        }
        let sent = async {
            let bot_ref = resolve_peer_ref(client, &st.ctx.session,
                &json!({"username": bot_name.trim_start_matches('@')})).await?;
            let peer_ref = resolve_peer_ref(client, &st.ctx.session,
                &json!({"chat_id": chat_id})).await?;
            let bot_input: grammers_tl_types::enums::InputUser = bot_ref.into();
            let peer_input: grammers_tl_types::enums::InputPeer = peer_ref.into();
            // Another poller on the same inline bot (a still-running
            // MCUB) can steal the form_ query and answer its own
            // "Form not found" article. Detect that article and
            // retry: the next query usually lands on RCUB's poller.
            let mut last_err = String::new();
            // Short retries only: a second poller on the same bot
            // (old MCUB still running) steals about half the queries,
            // and a long retry chain just delays the plain fallback
            // by ~25 s. Five tries over ~4.5 s, then fallback.
            for attempt in 0..5 {
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_millis(
                        300 * (1u64 << (attempt - 1)))).await;
                }
                api_gate("GetInlineBotResults")?;
                let results = inline::mtproto_get_inline_bot_results(
                    client, bot_input.clone(), peer_input.clone(), &form_id, "",
                ).await.map_err(|e| e.to_string())?;
                let grammers_tl_types::enums::messages::BotResults::Results(results) = results;
                // Accept only our own form article: id == form_id
                // and title from FormSession::to_inline_result. A
                // stolen query (another poller, any langpack) or a
                // not-found/denial article is retried, never sent.
                let result_id = results.results.iter().find_map(|r| {
                    let (id, title) = match r {
                        grammers_tl_types::enums::BotInlineResult::Result(t) =>
                            (&t.id, t.title.clone().unwrap_or_default()),
                        grammers_tl_types::enums::BotInlineResult::BotInlineMediaResult(t) =>
                            (&t.id, t.title.clone().unwrap_or_default()),
                    };
                    if id == &form_id
                        && (title == "Inline Form" || title == "Media") {
                        Some(id.clone())
                    } else { None }
                });
                let Some(result_id) = result_id else {
                    last_err = "inline form query answered by another poller (Form not found); stop the other MCUB/RCUB polling this bot".into();
                    continue;
                };
                api_gate("SendInlineBotResult")?;
                inline::mtproto_send_inline_bot_result(
                    client, peer_input.clone(), results.query_id, &result_id, false,
                ).await.map_err(|e| e.to_string())?;
                return Ok::<(), String>(());
            }
            Err(last_err)
        }.await;
        match sent {
            Ok(()) => return (true, form_id),
            Err(e) => eprintln!(" [inline] form {form_id} inline send failed ({e}); plain fallback"),
        }
    }
    if bot_username(st).await.is_none() {
        eprintln!(" [inline] form {form_id}: no inline bot configured; plain fallback");
    }
    // Fallback: plain userbot message, buttons as rich rows. Media
    // forms with a URL keep the media; local-file media was already
    // handled by the caller through build_input_media.
    let peer_ref = match resolve_peer_ref(client, &st.ctx.session, &json!({"chat_id": chat_id})).await {
        Ok(peer_ref) => peer_ref,
        Err(e) => {
            eprintln!(" [inline] form fallback peer: {e}");
            return (false, form_id);
        }
    };
    // session.text already has tg-button rows extracted into the
    // keyboard; rich_text would re-print button labels in the body.
    // Convert rich tags (details/p/tg-pill/...) to plain-message HTML
    // so the fallback never shows raw markup.
    let mut html = if session.text.trim().is_empty() {
        session.rich_text.clone().unwrap_or_default()
    } else {
        session.text.clone()
    };
    let markdown = session.parse_mode.eq_ignore_ascii_case("markdown")
        && !looks_like_html(&html);
    if !markdown {
        html = inline::rich_html_to_plain_html(&html);
        if let Some(kb) = &session.fallback_keyboard() {
            if !kb.is_empty() {
                let rows: Vec<String> = kb.rows.iter()
                    .filter(|row| !row.is_empty())
                    .map(|row| row.iter()
                        .map(|b| format!("[ {} ]", esc(&b.text)))
                        .collect::<Vec<_>>().join(" "))
                    .collect();
                if !rows.is_empty() {
                    html = format!("{html}\n\n{}", rows.join("\n"));
                }
            }
        }
    }
    let mut spec = MsgSpec {
        text: String::new(),
        reply,
        silent,
        ..Default::default()
    };
    let parsed = spec_from_json(&json!({
        "html": html,
        "raw_text": session.text,
        "parse_mode": if markdown { "markdown" } else { "html" },
    }), st.ctx.premium(), None);
    spec.text = parsed.text;
    spec.entities = parsed.entities;
    let media = match &session.media {
        Some(media_ref) if media_ref.url.starts_with("http") => {
            let payload = json!({
                "file_url": media_ref.url,
                "media_kind": format!("{:?}", media_ref.media_type).to_lowercase(),
            });
            build_input_media(client, &st.ctx, &payload).await.ok()
        }
        _ => None,
    };
    match send_spec(client, &st.ctx, peer_ref, &spec, media, None).await {
        // Plain fallback delivered: callers may delete the command.
        Ok(_) => (true, form_id),
        Err(e) => {
            eprintln!(" [inline] form fallback send: {e}");
            (false, form_id)
        }
    }
}

fn form_session_from_output(
    o: &pymodules::PyOutput,
    st: &State,
    rich: bool,
) -> inline::FormSession {
    let form = &o.form;
    let ttl = form.get("ttl").and_then(Json::as_u64)
        .unwrap_or(inline::DEFAULT_MODULE_FORM_TTL);
    let mut session = if rich {
        // Original rich_form: rich_text/rich_message is the page,
        // buttons= is separate reply markup, rich_buttons= are page
        // rows appended to the HTML. Nothing is folded into anything
        // else, and markdown/rtl/noautolink/files survive to the
        // MTProto answer (they used to be dropped here, leaving a
        // plain article or an empty form).
        let rich_html = o.rich.get("rich_html").and_then(Json::as_str)
            .map(str::to_string)
            .filter(|h| !h.trim().is_empty())
            .or_else(|| o.rich.get("rich_blocks_html").and_then(Json::as_str)
                .map(str::to_string)
                .filter(|h| !h.trim().is_empty()))
            // Auto-patch module rich HTML without rewriting the
            // module: unescape safe fragments (table cells), and
            // without Premium premium emoji become plain emoji.
            .map(|h| inline::patch_module_rich_html(&h, st.ctx.premium()));
        let rich_markdown = o.rich.get("rich_markdown").and_then(Json::as_str)
            .map(str::to_string)
            .filter(|h| !h.trim().is_empty());
        let mut session = match (rich_html, rich_markdown) {
            (Some(html), _) => inline::FormSession::rich(html),
            (None, Some(markdown)) => {
                let mut session = inline::FormSession::new(o.html.clone());
                session.rich_markdown = Some(markdown);
                session
            }
            (None, None) => inline::FormSession::rich(
                inline::patch_module_rich_html(&o.html, st.ctx.premium())),
        };
        // Fallback text shown by non-rich clients (original `text=`).
        if let Some(text) = o.rich.get("fallback_text").and_then(Json::as_str)
            .filter(|t| !t.trim().is_empty())
        {
            session.text = text.to_string();
        }
        session.rich_rtl = o.rich.get("rtl").and_then(Json::as_bool).unwrap_or(false);
        session.rich_noautolink = o.rich.get("noautolink")
            .and_then(Json::as_bool).unwrap_or(false);
        if let Some(files) = o.rich.get("files").filter(|f| f.is_array()) {
            session.rich_files = files.clone();
        }
        session
    } else {
        let html = py_html_with_buttons(&o.html, &o.buttons);
        let mut session = inline::FormSession::new(html);
        session.parse_mode = match o.parse_mode.as_deref() {
            Some("markdown") | Some("md") => "Markdown".into(),
            Some("none") => "None".into(),
            _ => "HTML".into(),
        };
        session
    };
    if let Some(form_id) = form.get("form_id").and_then(Json::as_str).filter(|s| !s.is_empty()) {
        session.id = form_id.to_string();
    }
    session = session
        .with_owner(st.ctx.owner_id())
        .with_allow(allow_from_form(form, st.ctx.owner_id()))
        .with_ttl(ttl);
    if !o.buttons.is_empty() {
        session = session.with_keyboard(py_keyboard(&o.buttons));
    }
    // Media form: URL media goes through the inline result; a local
    // file cannot, send_form falls back to a userbot media message.
    if let Some(media) = form.get("media").filter(|m| m.is_object()) {
        let media_kind = form.get("media_kind").and_then(Json::as_str)
            .or_else(|| media.get("media_kind").and_then(Json::as_str))
            .unwrap_or("photo");
        if let Some(url) = payload_str(media, "file_url").or_else(|| payload_str(media, "url")) {
            session = session.with_media(url.to_string(), inline::MediaType::parse(media_kind));
        }
    }
    session.data = form.clone();
    session
}


async fn handle_click_output(
    client: &Client, st: &Arc<State>, o: &pymodules::PyOutput,
    fallback_chat: i64, fallback_msg: i32,
) {
    let extra = &o.extra;
    let mut data: Option<Vec<u8>> = match extra.get("data") {
        Some(Json::String(s)) if !s.is_empty() => Some(s.as_bytes().to_vec()),
        Some(Json::Array(a)) => Some(a.iter()
            .filter_map(|v| v.as_u64().map(|n| n as u8)).collect()),
        _ => None,
    };
    if data.is_none() {
        // Resolve index/text against buttons carried on the object.
        let index = extra.get("index").and_then(Json::as_u64)
            .map(|n| n as usize);
        let text = extra.get("text").and_then(Json::as_str);
        let flat: Vec<&pymodules::PyButton> =
            o.buttons.iter().flatten().collect();
        let chosen = index.and_then(|i| flat.get(i).copied())
            .or_else(|| text.and_then(|want| flat.iter().copied()
                .find(|b| b.text == want)))
            .or_else(|| flat.first().copied());
        if let Some(b) = chosen {
            if let Some(d) = &b.data {
                if !d.is_empty() {
                    data = Some(d.as_bytes().to_vec());
                }
            }
        }
    }
    let Some(data) = data else {
        eprintln!(" [py] click: no callback data to press");
        return;
    };
    let inline_id = extra.get("inline_message_id")
        .and_then(Json::as_str).filter(|s| !s.is_empty());
    let (chat_id, msg_id) = if let Some(parsed) =
        inline_id.and_then(inline::InlineMessageId::parse)
    {
        (parsed.peer_id.or(parsed.owner_id).unwrap_or(fallback_chat),
         parsed.id as i32)
    } else {
        (o.chat_id.unwrap_or(fallback_chat),
         o.message_id.map(|i| i as i32).unwrap_or(fallback_msg))
    };
    if chat_id == 0 || msg_id == 0 {
        eprintln!(" [py] click: no peer/message");
        return;
    }
    match resolve_peer_ref(client, &st.ctx.session,
        &json!({"chat_id": chat_id})).await
    {
        Ok(peer_ref) => {
            let peer: grammers_tl_types::enums::InputPeer = peer_ref.into();
            if let Err(e) = client.invoke(
                &grammers_tl_types::functions::messages::GetBotCallbackAnswer {
                    game: false, peer, msg_id,
                    data: Some(data), password: None,
                }).await
            {
                eprintln!(" [py] click failed: {e}");
            }
        }
        Err(e) => eprintln!(" [py] click peer: {e}"),
    }
}

async fn render_py_outputs(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    outputs: Vec<pymodules::PyOutput>,
) {
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    for o in outputs {
        match o.kind.as_str() {
            "edit" => {
                let target_chat = o.chat_id.unwrap_or(chat_id);
                let target_id = o.message_id.map(|i| i as i32).unwrap_or_else(|| msg.id());
                if !msg.outgoing() && o.message_id.is_none() && o.chat_id.is_none() {
                    // Watcher on someone else's message: edit becomes reply.
                    let html = py_html_with_buttons(&o.html, &o.buttons);
                    let spec = spec_from_output(&o, st.ctx.premium(), Some(&html));
                    if let Ok(peer_ref) = resolve_peer_ref(client, &st.ctx.session,
                        &json!({"chat_id": chat_id})).await
                    {
                        let media = if has_media_payload(&o.extra) {
                            build_input_media(client, &st.ctx, &media_payload_of(&o.extra)).await.ok()
                        } else {
                            None
                        };
                        let _ = send_spec(client, &st.ctx, peer_ref, &spec, media, None).await;
                    }
                    continue;
                }
                let html = py_html_with_buttons(&o.html, &o.buttons);
                let spec = spec_from_output(&o, st.ctx.premium(), Some(&html));
                let media = if has_media_payload(&o.extra) {
                    build_input_media(client, &st.ctx, &media_payload_of(&o.extra)).await.ok()
                } else {
                    None
                };
                if target_chat == chat_id && target_id == msg.id() && media.is_none()
                    && !spec.needs_raw_send()
                {
                    if api_gate("EditMessage").is_ok() {
                        let _ = msg.edit(spec.input_message()).await;
                    }
                } else if let Ok(peer_ref) = resolve_peer_ref(client, &st.ctx.session,
                    &json!({"chat_id": target_chat})).await
                {
                    let _ = raw_edit(client, peer_ref, target_id, &spec, media, None, false).await;
                }
            }
            "edit_rich" => {
                let action = o.extra.clone();
                match build_rich(client, &st.ctx, &action, &o.buttons).await {
                    Ok((rich, fallback)) => {
                        let target_chat = o.chat_id.unwrap_or(chat_id);
                        let target_id = o.message_id.map(|i| i as i32).unwrap_or_else(|| msg.id());
                        let mut done = false;
                        if let Ok(peer_ref) = resolve_peer_ref(client, &st.ctx.session,
                            &json!({"chat_id": target_chat})).await
                        {
                            let peer_input: grammers_tl_types::enums::InputPeer = peer_ref.into();
                            if api_gate("EditMessage").is_ok() {
                                done = inline::mtproto_edit_rich_message(
                                    client, peer_input, target_id, rich, &fallback, None,
                                ).await.is_ok();
                            }
                        }
                        if !done {
                            let html = py_html_with_buttons(&o.html, &o.buttons);
                            edit(msg, &html).await;
                        }
                    }
                    Err(e) => eprintln!(" [py] edit_rich: {e}"),
                }
            }
            "reply" => {
                let target_chat = o.chat_id.unwrap_or(chat_id);
                let html = py_html_with_buttons(&o.html, &o.buttons);
                let mut spec = spec_from_output(&o, st.ctx.premium(), Some(&html));
                if spec.reply.is_none() && target_chat == chat_id {
                    spec.reply = Some(ReplySpec {
                        msg_id: Some(msg.id()), ..Default::default()
                    });
                }
                if let Ok(peer_ref) = resolve_peer_ref(client, &st.ctx.session,
                    &json!({"chat_id": target_chat})).await
                {
                    let album = o.extra.get("files")
                        .and_then(Json::as_array)
                        .map(|a| a.len() > 1).unwrap_or(false);
                    if album {
                        let _ = send_album(
                            client, &st.ctx, peer_ref, &o.extra, &spec)
                            .await;
                    } else {
                        let media = if has_media_payload(&o.extra) {
                            build_input_media(client, &st.ctx, &media_payload_of(&o.extra)).await.ok()
                        } else {
                            None
                        };
                        let _ = send_spec(client, &st.ctx, peer_ref, &spec, media, None).await;
                    }
                }
            }
            "inline_form" | "rich_form" => {
                let rich = o.kind == "rich_form";
                let session = form_session_from_output(&o, st, rich);
                let auto_send = o.form.get("auto_send").and_then(Json::as_bool).unwrap_or(true);
                let reply = reply_spec_from(&o.extra);
                send_form(client, st, o.chat_id.unwrap_or(chat_id), session, reply, o.silent, auto_send).await;
            }
            "click" => {
                handle_click_output(client, st, &o, chat_id, msg.id()).await;
            }
            "inline" | "inline_temp" | "callback_answer" | "delete_form"
            | "live_edit" => {
                // Inline-query/callback outputs are rendered by their
                // own paths, never as chat messages. live_edit was
                // already executed via RPC mid-handler; the output
                // only carries the final text for pipeline/result
                // consumers and must not be re-rendered.
            }
            other => eprintln!(" [py] unknown output kind {other}"),
        }
    }
}

/// Outputs of deleted/raw/read/typing event handlers: no anchor
/// message, so only outputs carrying (or inheriting) a chat render —
/// `reply` sends to that chat, `edit` needs an explicit message_id,
/// forms go to their chat. Anything else is logged, not dropped mute.
async fn render_py_outputs_detached(
    client: &Client,
    st: &Arc<State>,
    outputs: Vec<pymodules::PyOutput>,
    fallback_chat_id: i64,
) {
    for o in outputs {
        let chat_id = o.chat_id.unwrap_or(fallback_chat_id);
        match o.kind.as_str() {
            "reply" if chat_id != 0 => {
                let html = py_html_with_buttons(&o.html, &o.buttons);
                let spec = spec_from_output(&o, st.ctx.premium(), Some(&html));
                if let Ok(peer_ref) = resolve_peer_ref(client, &st.ctx.session,
                    &json!({"chat_id": chat_id})).await
                {
                    let media = if has_media_payload(&o.extra) {
                        build_input_media(client, &st.ctx, &media_payload_of(&o.extra)).await.ok()
                    } else {
                        None
                    };
                    let _ = send_spec(client, &st.ctx, peer_ref, &spec, media, None).await;
                }
            }
            "edit" if chat_id != 0 && o.message_id.is_some() => {
                let html = py_html_with_buttons(&o.html, &o.buttons);
                let spec = spec_from_output(&o, st.ctx.premium(), Some(&html));
                let media = if has_media_payload(&o.extra) {
                    build_input_media(client, &st.ctx, &media_payload_of(&o.extra)).await.ok()
                } else {
                    None
                };
                if let Ok(peer_ref) = resolve_peer_ref(client, &st.ctx.session,
                    &json!({"chat_id": chat_id})).await
                {
                    let _ = raw_edit(client, peer_ref,
                                     o.message_id.unwrap_or(0) as i32,
                                     &spec, media, None, false).await;
                }
            }
            "inline_form" | "rich_form" if chat_id != 0 => {
                let rich = o.kind == "rich_form";
                let session = form_session_from_output(&o, st, rich);
                let auto_send = o.form.get("auto_send").and_then(Json::as_bool).unwrap_or(true);
                send_form(client, st, chat_id, session, None, o.silent, auto_send).await;
            }
            "click" => {
                handle_click_output(client, st, &o, chat_id, 0).await;
            }
            "inline" | "inline_temp" | "callback_answer" | "delete_form"
            | "live_edit" => {}
            other => eprintln!(
                " [py] detached event output {other} not rendered (chat_id={chat_id})"),
        }
    }
}

fn split_chosen_query(query: &str, result_id: &str) -> (String, String) {
    if let Some(rest) = query.strip_prefix(result_id) {
        let typed = rest.trim_start().to_string();
        return (result_id.to_string(), typed);
    }
    let mut parts = query.splitn(2, char::is_whitespace);
    let temp_id = parts.next().unwrap_or(result_id).to_string();
    let typed = parts.next().unwrap_or("").trim().to_string();
    if temp_id.is_empty() {
        (result_id.to_string(), query.to_string())
    } else {
        (temp_id, typed)
    }
}

/// Chosen-handler outputs: edit the inline message when we have its
/// id, otherwise send forms/replies to the form's chat.
async fn render_chosen_outputs(
    st: &Arc<State>,
    inline_message_id: Option<&str>,
    outputs: Vec<pymodules::PyOutput>,
) {
    let token = st.cfg.lock().await.inline_bot_token.clone();
    for o in outputs {
        match o.kind.as_str() {
            "edit" | "edit_rich" => {
                if let (Some(token), Some(inline_id)) = (&token, inline_message_id) {
                    let mut done = false;
                    if o.kind == "edit_rich" {
                        match build_rich(&st.client, &st.ctx, &o.extra, &[]).await {
                            Ok((rich, fallback)) => {
                                let markup = py_keyboard(&o.buttons).to_reply_markup();
                                match edit_inline_rich(
                                    &st.client, inline_id, rich, &fallback, markup,
                                ).await {
                                    Ok(()) => done = true,
                                    Err(e) => eprintln!(
                                        " [inline] chosen edit_rich failed ({e}); plain edit fallback"),
                                }
                            }
                            Err(e) => eprintln!(
                                " [inline] chosen edit_rich build failed ({e}); plain edit fallback"),
                        }
                    }
                    if !done {
                        let bot = inline::BotApiClient::new(token.clone());
                        let kb = py_keyboard(&o.buttons);
                        let _ = bot.edit_message_text(
                            &inline::EditTarget::InlineMessage(inline_id.to_string()),
                            &o.html,
                            Some("HTML"),
                            Some(&kb),
                        ).await;
                    }
                }
            }
            "inline_form" | "rich_form" => {
                if let Some(chat_id) = o.chat_id {
                    let session = form_session_from_output(&o, st, o.kind == "rich_form");
                    send_form(&st.client, st, chat_id, session, None, o.silent, true).await;
                }
            }
            "reply" => {
                if let Some(chat_id) = o.chat_id {
                    let html = py_html_with_buttons(&o.html, &o.buttons);
                    let spec = spec_from_output(&o, st.ctx.premium(), Some(&html));
                    if let Ok(peer_ref) = resolve_peer_ref(&st.client, &st.ctx.session,
                        &json!({"chat_id": chat_id})).await
                    {
                        let _ = send_spec(&st.client, &st.ctx, peer_ref, &spec, None, None).await;
                    }
                }
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// System form commands (man rich / api_protection / clear confirm / tr)
// ---------------------------------------------------------------------------

async fn sync_prefix(st: &State, prefix: &str) {
    std::env::set_var("RCUB_PREFIX", prefix);
    if let Some(py) = &st.py {
        py.set_prefix(prefix).await;
    }
}

fn sync_man_meta(st: &State) {
    if let Some(py) = &st.py {
        let mut names = py.modules();
        for m in py.command_meta() {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&m.module)) {
                names.push(m.module.clone());
            }
        }
        system::set_user_modules(names);
        system::set_user_command_meta(py.command_meta().into_iter().map(|m| {
            system::UserCommandMeta {
                name: m.name, module: m.module, stem: m.stem,
                channel: m.channel,
                aliases: m.aliases, doc: m.doc,
                doc_ru: m.doc_ru, doc_en: m.doc_en,
            }
        }).collect());
        system::set_user_module_meta(py.module_meta().into_iter().map(|m| {
            system::UserModuleMeta {
                name: m.name, stem: m.stem, author: m.author,
                version: m.version, description: m.description,
                banner: m.banner, framework: m.framework, style: m.style,
            }
        }).collect());
    }
}

/// Rich-edit an inline form message in place (original
/// `InlineMessage.edit_rich` / rich_form initial render). The Bot API
/// cannot answer inline queries with rich_message, so rich forms are
/// first sent as a plain article and immediately rich-edited once
/// their inline_message_id is known; the keyboard rides as the
/// reply_markup, tg-buttons inside the HTML stay page buttons.
async fn rich_edit_inline_kb(
    st: &State,
    inline_id: &str,
    rich_html: &str,
    kb: &inline::InlineKeyboard,
) -> bool {
    let Some(parsed) = inline::InlineMessageId::parse(inline_id) else {
        eprintln!(" [inline] rich_edit_inline: bad inline_message_id {inline_id:?}");
        return false;
    };
    let rich = match inline::html_to_input_rich_message(
        rich_html,
        &[],
        inline::RichOptions::default(),
    ) {
        Ok(rich) => rich,
        Err(e) => {
            // Silent build failure here used to drop man pagination
            // to the plain Bot API edit with no log line at all.
            eprintln!(" [inline] rich_edit_inline build failed ({e})");
            return false;
        }
    };
    let fallback = inline::parse_rich_form(rich_html).text_html;
    let fallback = inline::rich_html_to_plain_html(&fallback);
    let fallback_text = grammers_client::parsers::parse_html_message(
        &preprocess_premium_html(&fallback),
    )
    .0;
    if let Err(e) = api_gate("EditInlineBotMessage") {
        eprintln!(" [inline] rich_edit_inline gated ({e})");
        return false;
    }
    // Inline rich edits must be issued by the bot account
    // (original `_inline_client`); the user client gets
    // BOT_METHOD_INVALID and the form silently stayed plain.
    let client = inline::mtproto_bot_client()
        .unwrap_or_else(|| st.client.clone());
    match inline::mtproto_edit_inline_rich_message(
        &client,
        &parsed,
        rich,
        &fallback_text,
        kb.to_reply_markup(),
    )
    .await
    {
        Ok(_) => true,
        // Pressing the current page / clamped </> re-renders the
        // same page: not modified means the rich page already
        // shows exactly this, it is NOT a failure. Treating it as
        // one dropped the form to the plain Bot API edit and the
        // rich design turned plain on a page-button press.
        Err(e) if e.to_string().contains("MESSAGE_NOT_MODIFIED") => true,
        Err(e) => {
            eprintln!(" [inline] rich_edit_inline failed ({e})");
            false
        }
    }
}

/// Option-keyboard variant used by terminal rich cards.
async fn rich_edit_inline(
    st: &Arc<State>,
    inline_id: &str,
    html: &str,
    kb: &inline::InlineKeyboard,
) -> bool {
    rich_edit_inline_kb(st, inline_id, html, kb).await
}

/// Detail/search man buttons (man.py `_build_buttons`): [< Back, Close].
fn man_detail_buttons(lang: &str) -> Vec<Vec<pymodules::PyButton>> {
    system_buttons(vec![vec![
        ("< Back".to_string(), "man_page_0".to_string(), String::new()),
        (
            if lang == "ru" { "Закрыть".to_string() } else { "Close".to_string() },
            "man_close".to_string(),
            String::new(),
        ),
    ]])
}

async fn man_form_cmd(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    prefix: &str,
    lang: &str,
) {
    sync_man_meta(st);
    if bot_username(st).await.is_none() {
        // Rich form needs the inline bot; without it say so
        // instead of showing the old plain blockquote list.
        edit(msg, man_no_inline_text(lang)).await;
        return;
    }
    // man.py cmd_man: no args -> paginated list, args -> detail/search
    // with Back/Close; `-f` alone is still the list.
    let query: Vec<&str> = args.split_whitespace().filter(|w| *w != "-f").collect();
    let show_hidden = args.split_whitespace().any(|w| w == "-f");
    let rich_html = system::man_rich_html(args, prefix, lang, 0);
    let buttons = if query.is_empty() {
        system_buttons(system::man_buttons_hidden(0, lang, show_hidden))
    } else {
        man_detail_buttons(lang)
    };
    let kb = py_keyboard(&buttons);
    let mut session = inline::FormSession::rich(rich_html.clone())
        .with_owner(st.ctx.owner_id())
        .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
        .with_ttl(900)
        .with_keyboard(kb.clone());
    session.data = json!({"system": "man", "args": args, "page": 0});
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let (sent, form_id) = send_form_id(client, st, chat_id, session, None, false, true).await;
    if sent {
        // Initial render must be rich (man.py rich_form), not the
        // plain Bot API article: rich-edit as soon as the chosen
        // result binds the inline_message_id.
        let rx = st.inline_shared.forms.wait_inline_id(&form_id);
        if let Ok(Ok(inline_id)) = tokio::time::timeout(Duration::from_secs(5), rx).await {
            rich_edit_inline_kb(st, &inline_id, &rich_html, &kb).await;
        }
        if api_gate("DeleteMessages").is_ok() {
            let _ = msg.delete().await;
        }
    } else {
        edit(msg, man_no_inline_text(lang)).await;
    }
}

async fn api_protection_form_cmd(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    lang: &str,
) -> bool {
    if bot_username(st).await.is_none() {
        return false;
    }
    let (text, rows) = system::api_protection_form(lang);
    let buttons = system_buttons(rows);
    let mut session = inline::FormSession::new(text)
        .with_owner(st.ctx.owner_id())
        .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
        .with_ttl(200)
        .with_keyboard(py_keyboard(&buttons));
    session.data = json!({"system": "api_protection"});
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let sent = send_form(client, st, chat_id, session, None, false, true).await;
    if sent {
        if api_gate("DeleteMessages").is_ok() {
            let _ = msg.delete().await;
        }
        return true;
    }
    // Inline form did not deliver (bot not answering form_ queries):
    // keep the command message and show the config text instead of
    // deleting it and leaving a "Form not found" article behind.
    false
}

async fn clear_form_cmd(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    kind: &str,
    _prefix: &str,
    lang: &str,
) -> bool {
    if bot_username(st).await.is_none() {
        return false;
    }
    let (text, rows) = system::clear_confirm_form(kind, lang);
    // system data is generic (db/modules/cache/cancel); namespace it
    // so module raw callbacks cannot collide with the confirm form.
    let rows: Vec<Vec<(String, String, String)>> = rows.into_iter().map(|row| {
        row.into_iter().map(|(label, data, style)| {
            (label, format!("clear_{data}"), style)
        }).collect()
    }).collect();
    let buttons = system_buttons(rows);
    let mut session = inline::FormSession::new(text)
        .with_owner(st.ctx.owner_id())
        .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
        .with_ttl(200)
        .with_keyboard(py_keyboard(&buttons));
    session.data = json!({"system": "clear", "kind": kind});
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let sent = send_form(client, st, chat_id, session, None, false, true).await;
    if sent && api_gate("DeleteMessages").is_ok() {
        let _ = msg.delete().await;
    }
    sent
}

/// tr with reply/quote + loading phase (original tr.py): edit the
/// loading text, translate the quoted/replied text when args carry no
/// text of their own, edit the result in.
async fn tr_cmd_main(msg: &Message, args: &str, lang: &str) {
    let quote = match msg.reply_header() {
        Some(grammers_tl_types::enums::MessageReplyHeader::Header(h)) => h.quote_text,
        _ => None,
    };
    let reply_text = if quote.is_none() {
        match msg.get_reply().await {
            Ok(Some(reply)) => Some(reply.text().to_string()),
            _ => None,
        }
    } else {
        None
    };
    // Original: no loading edit on the no_args/specify_text errors.
    let words: Vec<&str> = args.split_whitespace().collect();
    let two_letters = words.first()
        .map(|w| w.chars().count() == 2 && w.chars().all(|c| c.is_alphabetic()))
        .unwrap_or(false);
    let has_text = quote.as_deref().is_some_and(|q| !q.is_empty())
        || reply_text.as_deref().is_some_and(|r| !r.trim().is_empty())
        || words.len() >= 2
        || (words.len() == 1 && !two_letters);
    if has_text {
        edit(msg, &system::tr_loading_text(lang)).await;
    }
    let args_owned = args.to_string();
    let lang_owned = lang.to_string();
    let result = tokio::task::spawn_blocking(move || {
        system::tr_with_reply(&args_owned, reply_text.as_deref(), quote.as_deref(), &lang_owned)
    }).await.unwrap_or_else(|_| "❌ translate failed".to_string());
    edit(msg, &result).await;
}


// ---------------------------------------------------------------------------
// Second-pass system forms (installation / sec / cfg) rendered through
// InlineShared like man/api_protection/clear: the form is registered in
// the shared store, sent as an inline-bot result, callbacks edit it in
// place (handle_system_callback). Without a bot the command falls back
// to the system.rs text screen where one exists.
// ---------------------------------------------------------------------------

fn kb_rows(rows: Vec<Vec<(String, String, String)>>) -> inline::InlineKeyboard {
    py_keyboard(&system_buttons(rows))
}

fn btn(label: &str, data: &str, style: &str) -> (String, String, String) {
    (label.to_string(), data.to_string(), style.to_string())
}

fn switch_btn(label: &str, query: &str, style: &str) -> inline::InlineButton {
    let mut b = inline::InlineButton::switch_current(label.to_string(), query.to_string());
    if let Some(s) = inline::ButtonStyle::parse(style) {
        b = b.with_style(s);
    }
    b
}

/// config.json as serde JSON (module_configs/trusted_*/personal_rules
/// live in Config.extra, so a raw read/write round-trips them).
fn read_config_value() -> Json {
    std::fs::read_to_string(cfg_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({}))
}

fn write_config_value(v: &Json) -> Result<(), String> {
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    std::fs::write(cfg_path(), text).map_err(|e| e.to_string())
}

fn support_text(lang: &str) -> String {
    let click = match lang {
        "ru" => "клик",
        "uk" => "натисни",
        _ => "click",
    };
    format!(
        "{} Support: <a href=\"https://t.me/+kwehq1TcgnVhZjcy\">{click}</a>",
        tg("5429571366384842791", "🔎")
    )
}

fn source_text(lang: &str) -> String {
    match lang {
        "ru" => "Исходный код можно прочитать <a href='https://github.com/emilyyessheis/RCUB'>тут</a>".into(),
        "uk" => "Вихідний код можна прочитати <a href='https://github.com/emilyyessheis/RCUB'>тут</a>".into(),
        _ => "The source code can be read <a href='https://github.com/emilyyessheis/RCUB'>here</a>".into(),
    }
}

// ---------------------------------------------------------- installation
// installation.py: loading -> choose_category -> choose -> guide,
// every button allow_user="all", back goes to choose_category.

fn installation_screen(data: &str, lang: &str, owner_id: i64, premium: bool)
    -> Option<(String, inline::InlineKeyboard)>
{
    let ru = lang == "ru";
    let wordmark = mcub_wordmark(owner_id, premium);
    let back = vec![btn("< Back", "inst_cat", "")];
    let (text, rows): (String, Vec<Vec<(String, String, String)>>) = match data {
        "inst_cat" | "inst_back" => (
            format!("<b>{wordmark} installation</b>\n\n{}",
                if ru { "Выберите тип устройства:" } else { "Select device type:" }),
            vec![vec![
                btn(if ru { "Телефон" } else { "Phone" }, "inst_phone", ""),
                btn(if ru { "Виртуальный сервер" } else { "VDS" }, "inst_vds", ""),
            ]],
        ),
        "inst_phone" => (
            format!("<b>{wordmark} installation</b>\n\n{}",
                if ru { "Выберите платформу:" } else { "Choose your platform:" }),
            vec![vec![btn("Termux", "inst_termux", "")], back],
        ),
        "inst_vds" => (
            format!("<b>{wordmark} installation</b>\n\n{}",
                if ru { "Выберите платформу:" } else { "Choose your platform:" }),
            vec![
                vec![btn("Docker", "inst_docker", ""), btn("Linux x86_64", "inst_linux_x64", "")],
                vec![btn("Arch Linux", "inst_arch", ""), btn("Debian/Ubuntu", "inst_debian", "")],
                back,
            ],
        ),
        "inst_arch" | "inst_debian" | "inst_termux" | "inst_docker" | "inst_linux_x64" => {
            let guide = installation_guide(data, lang);
            (format!("{guide}\n\n{}", support_text(lang)), vec![back])
        }
        _ => return None,
    };
    Some((text, kb_rows(rows)))
}

fn installation_guide(platform: &str, lang: &str) -> String {
    let ru = lang == "ru";
    let (emoji_id, title, cmds) = match platform {
        "inst_arch" => ("5301033874367717956", "Arch Linux",
            "sudo pacman -Sy\nsudo pacman -S --noconfirm python3 git rust curl\ngit clone https://github.com/emilyyessheis/RCUB.git\ncd RCUB\n./install.sh\n./run.sh"),
        "inst_debian" => ("5300838891442413975", "Debian based",
            "sudo apt update\nsudo apt install -y python3 git cargo curl\ngit clone https://github.com/emilyyessheis/RCUB.git\ncd RCUB\n./install.sh\n./run.sh"),
        "inst_docker" => ("5300838891442413975", "Docker (VDS)",
            "mkdir -p ~/rcub && cd ~/rcub\ncurl -LO https://raw.githubusercontent.com/emilyyessheis/RCUB/main/compose.yaml\ndocker compose pull\ndocker compose up -d\ndocker compose logs -f"),
        "inst_linux_x64" => ("5300838891442413975", "Linux x86_64",
            "sudo apt update && sudo apt install -y python3 python3-venv curl git tar\nmkdir -p ~/rcub && cd ~/rcub\ncurl -L -o RCUB-linux-x86_64.tar.gz https://github.com/emilyyessheis/RCUB/releases/latest/download/RCUB-linux-x86_64.tar.gz\ntar -xzf RCUB-linux-x86_64.tar.gz\n./install.sh\n./run.sh"),
        _ => ("5300999883996536855", "Termux",
            "pkg update\npkg install -y python3 git curl tar\nmkdir -p ~/rcub && cd ~/rcub\ncurl -L -o RCUB-arm64.tar.gz https://github.com/emilyyessheis/RCUB/releases/latest/download/RCUB-arm64.tar.gz\ntar -xzf RCUB-arm64.tar.gz\n./install.sh\n./run.sh"),
    };
    let venv = tg("6010053926064232198", "🐱");
    let tip = tg("6010326080961910759", "❕");
    let elif_ = tg("5300792557335225091", "👩‍💻");
    let mut out = format!(
        "{} <b>{title}:</b>\n<pre>{cmds}</pre>",
        tg(emoji_id, "👩‍💻")
    );
    if platform == "inst_docker" {
        out += &if ru {
            "\n<b>Первый запуск:</b> откройте setup-wizard через SSH-туннель <code>ssh -L 8080:127.0.0.1:8080 user@vds</code>, затем http://127.0.0.1:8080/ . Данные лежат в ./data и переживают обновление образа.".to_string()
        } else {
            "\n<b>First run:</b> open the setup wizard through an SSH tunnel <code>ssh -L 8080:127.0.0.1:8080 user@vds</code>, then http://127.0.0.1:8080/ . Data lives in ./data and survives image updates.".to_string()
        };
    } else if platform == "inst_termux" {
        out += &if ru {
            format!("\n{venv}<b> Во избежание ошибок с <u>pydantic_core</u> и <u>Telethon</u> рекомендуем установить <u>Rust</u> и создать <u>venv</u>:</b>\n<pre>pkg install rust</pre>")
        } else {
            format!("\n{venv}<b> To avoid issues with <u>pydantic_core</u> and <u>Telethon</u>, we recommend installing <u>Rust</u>:</b>\n<pre>pkg install rust</pre>")
        };
    } else if ru {
        // Langpack quirk: arch = tip then venv, debian = venv then tip.
        let (first, second) = if platform == "inst_arch" {
            (&tip, &venv)
        } else {
            (&venv, &tip)
        };
        out += &format!(
            "\n{first}<b> При установке RCUB внутри <u><code>proot-distro</code></u> или <u><code>WSL</code></u> рекомендуется создать <u>venv</u>:</b>\n<pre>python3 -m venv .venv\nsource .venv/bin/activate</pre>\n{second} TIP: рекомендуем добавить это в конфиг shell (bash):\n<pre><code class=\"language-shell\">echo 'source $HOME/.venv/bin/activate' &gt;&gt; ~/.bashrc</code></pre>\n{elif_} <b>Для Fish:</b><pre><code class='language-shell'>echo 'source $HOME/.venv/bin/activate.fish' &gt;&gt; ~/.config/fish/config.fish</code></pre>"
        );
    } else {
        let tip_text = if platform == "inst_arch" {
            "We recommend adding this to the shell config (bash):"
        } else {
            "recommended to add to cfg shell (bash):"
        };
        out += &format!(
            "\n{venv}<b> When installing RCUB inside <u><code>proot-distro</code></u> or <u><code>WSL</code></u> it is recommended to create a <u>venv</u>:</b>\n<pre><code class=\"language-shell\">python3 -m venv .venv\nsource .venv/bin/activate # Bash\nsource .venv/bin/activate.fish # Fish</code></pre>\n{tip} TIP: {tip_text}\n<pre><code class=\"language-shell\">echo 'source $HOME/.venv/bin/activate' &gt;&gt; ~/.bashrc</code></pre>\n{elif_} <b>Fish:</b><pre><code class=\"language-shell\">echo 'source $HOME/.venv/bin/activate.fish' &gt;&gt; ~/.config/fish/config.fish</code></pre>"
        );
    }
    out
}

async fn installation_form_cmd(client: &Client, msg: &Message, st: &Arc<State>, lang: &str) {
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    if bot_username(st).await.is_none() {
        // No inline bot: the category screen as a plain edit.
        let (text, _kb) = installation_screen("inst_cat", lang, st.ctx.owner_id(), st.ctx.premium())
            .unwrap();
        edit(msg, &format!("{text}\n\n{}", support_text(lang))).await;
        return;
    }
    // Original: loading form + programmatic click + delete command.
    // Here the category screen is sent directly (same final state).
    let (text, kb) = installation_screen("inst_cat", lang, st.ctx.owner_id(), st.ctx.premium())
        .unwrap();
    let mut session = inline::FormSession::new(text)
        .with_owner(st.ctx.owner_id())
        .with_allow(inline::AllowUser::all())
        .with_ttl(900)
        .with_keyboard(kb);
    session.data = json!({"system": "installation"});
    send_form(client, st, chat_id, session, None, false, true).await;
    if api_gate("DeleteMessages").is_ok() {
        let _ = msg.delete().await;
    }
}

// ------------------------------------------------------------- setlang
// translations.py: bare .setlang -> inline form (primary locales with
// langbutton labels, two per row, + Other languages primary); other
// view lists the rest as 🏴‍☠️ {locale}, install-by-URL input (success),
// back to main (primary). Choosing a locale edits to lang_changed
// (no bold in the callback path, unlike the command path).

fn lang_button_label(lang: &str, locale: &str) -> Option<&'static str> {
    // langbutton section of the active pack (ru/en/uk have btn_ru/en/uk).
    Some(match (lang, locale) {
        ("ru", "ru") => "🇷🇺 Русский",
        ("ru", "en") => "🇬🇧 English",
        ("ru", "uk") => "🇺🇦 Українська",
        ("uk", "ru") => "🇷🇺 Російська",
        ("uk", "en") => "🇬🇧 English",
        ("uk", "uk") => "🇺🇦 Українська",
        (_, "ru") => "🇷🇺 Russian",
        (_, "en") => "🇬🇧 English",
        (_, "uk") => "🇺🇦 Ukrainian",
        _ => return None,
    })
}

fn setlang_screen(data: &str, lang: &str) -> (String, inline::InlineKeyboard) {
    let ru = lang == "ru";
    let locales = system::available_langs();
    let primary: Vec<&String> = locales.iter()
        .filter(|l| lang_button_label(lang, l).is_some()).collect();
    let other: Vec<&String> = locales.iter()
        .filter(|l| lang_button_label(lang, l).is_none()).collect();
    let locale_rows = |list: &[&String]| -> Vec<Vec<(String, String, String)>> {
        list.chunks(2).map(|chunk| chunk.iter().map(|locale| {
            let label = lang_button_label(lang, locale)
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("🏴‍☠️ {locale}"));
            btn(&label, &format!("lang_set_{locale}"), "")
        }).collect()).collect()
    };
    if data == "lang_other" {
        let mut text = format!("<b>{}</b>",
            if ru { "🌐 Выберите другой язык" } else { "🌐 Select another language" });
        if other.is_empty() {
            text += &format!("\n\n<i>{}</i>",
                if ru { "Дополнительные языки пока не установлены" }
                else { "No additional languages are installed yet" });
        }
        let mut kb = kb_rows(locale_rows(&other));
        kb = kb.row(vec![switch_btn(
            if ru { "➕ Установить язык по URL" } else { "➕ Install language from URL" },
            "lang_install https://", "success")]);
        kb = kb.row(vec![inline::InlineButton::callback(
            if ru { "🔙 Основные языки" } else { "🔙 Main languages" }, "lang_main")
            .with_style(inline::ButtonStyle::Primary)]);
        (text, kb)
    } else {
        let text = format!("<b>{} Select language</b>",
            tg("5472164874886846699", "✨"));
        let mut rows = locale_rows(&primary);
        rows.push(vec![btn(
            if ru { "🌐 Другие языки" } else { "🌐 Other languages" },
            "lang_other", "primary")]);
        (text, kb_rows(rows))
    }
}

async fn setlang_form_cmd(client: &Client, msg: &Message, st: &Arc<State>, lang: &str) -> bool {
    if bot_username(st).await.is_none() {
        return false; // system.rs text list fallback
    }
    let (text, kb) = setlang_screen("lang_main", lang);
    let mut session = inline::FormSession::new(text)
        .with_owner(st.ctx.owner_id())
        .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
        .with_ttl(900)
        .with_keyboard(kb);
    session.data = json!({"system": "setlang"});
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let sent = send_form(client, st, chat_id, session, None, false, true).await;
    if sent && api_gate("DeleteMessages").is_ok() {
        let _ = msg.delete().await;
    }
    sent
}

// ------------------------------------------------------------------- sec
// security_module.py .sec: 11 access categories, per-command and
// per-inline submenus, allow/deny all. State: trusted_access /
// trusted_cmd_access + personal_rules with sec_access markers (the
// marker field is ignored by system::collect_rules, so the grants
// enforce through is_allow exactly like tsec rules).

struct SecCategory {
    key: &'static str,
    label_ru: &'static str,
    label_en: &'static str,
    desc_ru: &'static str,
    desc_en: &'static str,
    cmds: &'static [&'static str],
}

// Labels/descs/cmds exactly as SEC_ACCESS_CATEGORIES in
// security_module.py (rows of two, aliases alone last).
const SEC_CATEGORIES: &[SecCategory] = &[
    SecCategory { key: "modules", label_ru: "Модули", label_en: "Modules",
        desc_ru: "выгрузка, очистка и управление уже установленными модулями",
        desc_en: "unloading, cleaning and managing installed modules", cmds: &[] },
    SecCategory { key: "loader", label_ru: "Установка модулей", label_en: "Module Loader",
        desc_ru: "установка внешних модулей из файлов, ссылок и пресетов",
        desc_en: "install external modules from files, links and presets",
        cmds: &["iload", "im", "loadmod", "lm", "dlm", "dlmod", "um",
                 "unloadmod", "ulm", "unlm", "reload",
                 "addrepo", "delrepo"] },
    SecCategory { key: "config", label_ru: "Конфиг", label_en: "Config",
        desc_ru: "настройки юзербота и базовые параметры",
        desc_en: "userbot settings and basic parameters",
        cmds: &["cfg", "config", "fcfg", "fconfig", "setprefix", "addalias", "delalias",
                 "setlang", "cleardb", "clearmodules", "clearcache", "api_protection",
                 "piped", "api_reset", "api_suspend", "unla", "iloadalias", "logs"] },
    SecCategory { key: "backup", label_ru: "Бэкапы", label_en: "Backups",
        desc_ru: "резервные копии базы и модулей",
        desc_en: "database and modules backup",
        cmds: &["backup", "restore", "restore_with"] },
    SecCategory { key: "terminal", label_ru: "Терминал", label_en: "Terminal",
        desc_ru: "системные shell-команды на сервере",
        desc_en: "system shell commands on server",
        cmds: &["t", "tkill", "write"] },
    SecCategory { key: "eval", label_ru: "Код / Eval", label_en: "Code / Eval",
        desc_ru: "eval и выполнение кода", desc_en: "eval and code execution",
        cmds: &["py", "js", "rb", "go", "rs"] },
    SecCategory { key: "security", label_ru: "Безопасность", label_en: "Security",
        desc_ru: "owner, security, targeted rules и доступы",
        desc_en: "owner, security, targeted rules and accesses",
        cmds: &["id", "rules", "security", "sec", "addsudo", "unsudo", "addadmin",
                 "unadmin", "tsec", "utsec", "sgroup"] },
    SecCategory { key: "system", label_ru: "Система", label_en: "System",
        desc_ru: "update, restart и системное обслуживание",
        desc_en: "update, restart and system maintenance",
        cmds: &["restart", "update", "stop", "rollback"] },
    SecCategory { key: "inline", label_ru: "Inline", label_en: "Inline",
        desc_ru: "использовать инлайн-команды и бота",
        desc_en: "use inline commands and bot", cmds: &[] },
    SecCategory { key: "callback", label_ru: "Callback", label_en: "Callback",
        desc_ru: "нажимать на callback-кнопки",
        desc_en: "press callback buttons", cmds: &[] },
    SecCategory { key: "aliases", label_ru: "Алиасы", label_en: "Aliases",
        desc_ru: "использовать алиасы и сокращения команд",
        desc_en: "use command aliases and shortcuts", cmds: &[] },
];

fn sec_category(key: &str) -> Option<&'static SecCategory> {
    SEC_CATEGORIES.iter().find(|c| c.key == key)
}

fn sec_state(cfg: &Json, uid: i64, cat: &str) -> bool {
    cfg.get("trusted_access")
        .and_then(|t| t.get(&uid.to_string()))
        .and_then(|t| t.get(cat))
        .and_then(Json::as_bool)
        .unwrap_or(cat == "aliases")
}

/// Group-granted access (shown as "разрешено (группа)", not toggleable
/// off here): any group rule of the user covering the category.
fn sec_group_state(cfg: &Json, uid: i64, cat: &str) -> bool {
    let sys_cfg = system::load_config_json();
    let _ = cfg;
    for group in system::load_groups(&sys_cfg) {
        if !group.users.contains(&uid) {
            continue;
        }
        for rule in &group.permissions {
            if rule.block {
                continue;
            }
            if rule.target == "*" || rule.target == "userbot:*" {
                return true;
            }
            if cat == "inline" && rule.target.starts_with("inline:") {
                return true;
            }
            if cat == "callback" && (rule.kind == "button" || rule.target.starts_with("callback:")) {
                return true;
            }
            if let Some(c) = sec_category(cat) {
                if c.cmds.iter().any(|cmd| {
                    rule.target == format!("userbot:{cmd}") || rule.target == *cmd
                }) {
                    return true;
                }
            }
        }
    }
    false
}

/// Snapshot lists for the two dynamic categories. "Modules" is every
/// registered command that no other category owns; "Inline" is every
/// registered inline handler. Enumerated at toggle time, like the
/// original: a blanket `userbot:*`/`inline:*` grant also covered
/// terminal/eval/config/security and the fcfg switch-inline
/// (audit_full/15 #2/#3), so it is never issued any more.
fn sec_snapshot(st: &State) -> (Vec<String>, Vec<String>) {
    let categorized: Vec<&str> = SEC_CATEGORIES
        .iter()
        .flat_map(|c| c.cmds.iter().copied())
        .collect();
    let module_cmds = all_command_names(st)
        .into_iter()
        .filter(|name| !categorized.contains(&name.as_str()))
        .collect();
    let inline_cmds = st
        .inline_shared
        .inline_handlers
        .list()
        .into_iter()
        .map(|h| h.pattern)
        .filter(|name| !SWITCH_SYSTEM_HEADS.contains(&name.as_str()))
        .collect();
    (module_cmds, inline_cmds)
}

fn sec_rules_for(
    cat: &SecCategory,
    module_cmds: &[String],
    inline_cmds: &[String],
) -> Vec<Json> {
    let marker = |kind: &str, target: String| json!({
        "type": kind, "target": target, "allow": "all", "sec_access": cat.key,
    });
    match cat.key {
        "inline" => inline_cmds
            .iter()
            .map(|cmd| marker("command", format!("inline:{cmd}")))
            .collect(),
        "callback" => vec![marker("button", "callback:*".into())],
        "modules" => module_cmds
            .iter()
            .map(|cmd| marker("command", format!("userbot:{cmd}")))
            .collect(),
        "aliases" => vec![],
        _ => cat.cmds.iter()
            .map(|cmd| marker("command", format!("userbot:{cmd}")))
            .collect(),
    }
}

/// Apply one category toggle: trusted_access + rewrite only the
/// personal_rules carrying this category's sec_access marker.
fn sec_apply_category(
    cfg: &mut Json,
    uid: i64,
    cat_key: &str,
    on: bool,
    module_cmds: &[String],
    inline_cmds: &[String],
) {
    let Some(cat) = sec_category(cat_key) else { return };
    if cfg.get("trusted_access").is_none() {
        cfg["trusted_access"] = json!({});
    }
    if cfg["trusted_access"].get(&uid.to_string()).is_none() {
        cfg["trusted_access"][uid.to_string()] = json!({});
    }
    cfg["trusted_access"][uid.to_string()][cat_key] = json!(on);
    if cfg.get("personal_rules").is_none() {
        cfg["personal_rules"] = json!({});
    }
    let key = uid.to_string();
    let mut rules: Vec<Json> = cfg["personal_rules"].get(&key)
        .and_then(Json::as_array).cloned().unwrap_or_default();
    rules.retain(|r| r.get("sec_access").and_then(Json::as_str) != Some(cat_key));
    if on {
        rules.extend(sec_rules_for(cat, module_cmds, inline_cmds));
    }
    if rules.is_empty() {
        if let Some(obj) = cfg["personal_rules"].as_object_mut() {
            obj.remove(&key);
        }
    } else {
        cfg["personal_rules"][key] = Json::Array(rules);
    }
}

fn sec_screen(uid: i64, lang: &str) -> (String, inline::InlineKeyboard) {
    let ru = lang == "ru";
    let cfg = read_config_value();
    let mut lines = String::new();
    for cat in SEC_CATEGORIES {
        let on = sec_state(&cfg, uid, cat.key);
        let group = !on && sec_group_state(&cfg, uid, cat.key);
        let icon = if on || group {
            tg("5260416304224936047", "✅")
        } else {
            tg("5260342697075416641", "❌")
        };
        let state = if group {
            if ru { "разрешено (группа)" } else { "allowed (group)" }
        } else if on {
            if ru { "разрешено" } else { "allowed" }
        } else if ru { "запрещено" } else { "denied" };
        lines += &format!(
            "{icon} {} - <em>{state}</em>\n└ {}\n",
            if ru { cat.label_ru } else { cat.label_en },
            if ru { cat.desc_ru } else { cat.desc_en },
        );
    }
    let text = format!(
        "{} <b>{} {uid}</b>\n<blockquote expandable>{}</blockquote>\n<em>{}</em>",
        tg("5258476306152038031", "🔒"),
        if ru { "Доступ owner для" } else { "Owner access for" },
        lines.trim_end(),
        if ru {
            "Если доступ выключен, бот просто проигнорирует соответствующие команды."
        } else {
            "If access is off, the bot will simply ignore the corresponding commands."
        },
    );
    let cat_btn = |cat: &SecCategory| {
        let on = sec_state(&cfg, uid, cat.key);
        btn(
            &format!("{} {}", if on { "✅" } else { "🚫" },
                if ru { cat.label_ru } else { cat.label_en }),
            &format!("sec_cat_{uid}_{}", cat.key),
            if on { "success" } else { "danger" },
        )
    };
    let pairs: Vec<Vec<(String, String, String)>> = SEC_CATEGORIES.chunks(2)
        .map(|chunk| chunk.iter().map(cat_btn).collect())
        .collect();
    let mut rows = pairs;
    rows.push(vec![
        btn(if ru { "📋 Команды" } else { "📋 Commands" },
            &format!("sec_cmds_{uid}_0"), "primary"),
        btn(if ru { "📋 Inline-команды" } else { "📋 Inline cmds" },
            &format!("sec_inl_{uid}_0"), "primary"),
    ]);
    rows.push(vec![
        btn(if ru { "Разрешить всё" } else { "Allow all" },
            &format!("sec_all_{uid}"), "success"),
        btn(if ru { "Запретить всё" } else { "Deny all" },
            &format!("sec_none_{uid}"), "danger"),
    ]);
    rows.push(vec![btn(
        if ru { "🙈 Закрыть это меню" } else { "🙈 Close this menu" },
        "sec_close", "primary")]);
    (text, kb_rows(rows))
}

/// All registered command names (registry + system + python modules).
fn all_command_names(st: &State) -> Vec<String> {
    let mut names: Vec<String> = COMMANDS.iter().map(|c| c.name.to_string()).collect();
    for name in system::SYSTEM_COMMANDS {
        if !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    if let Some(py) = &st.py {
        for name in py.commands() {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

fn sec_cmd_state(cfg: &Json, uid: i64, cmd: &str) -> bool {
    if let Some(v) = cfg.get("trusted_cmd_access")
        .and_then(|t| t.get(&uid.to_string()))
        .and_then(|t| t.get(cmd))
        .and_then(Json::as_bool)
    {
        return v;
    }
    for cat in SEC_CATEGORIES {
        if cat.cmds.contains(&cmd) {
            return sec_state(cfg, uid, cat.key);
        }
    }
    sec_state(cfg, uid, "modules")
}

fn sec_list_screen(st: &State, uid: i64, page: usize, inline_list: bool, lang: &str)
    -> (String, inline::InlineKeyboard)
{
    let ru = lang == "ru";
    let cfg = read_config_value();
    let names: Vec<String> = if inline_list {
        st.inline_shared.inline_handlers.list().iter()
            .map(|h| h.pattern.clone()).collect()
    } else {
        all_command_names(st)
    };
    let per = 10usize;
    let pages = names.len().div_ceil(per).max(1);
    let page = page.min(pages - 1);
    let shown = &names[page * per..((page + 1) * per).min(names.len())];
    let mut body = String::new();
    if shown.is_empty() {
        body = if ru { "Нет инлайн-команд".into() } else { "No inline commands".into() };
    }
    for name in shown {
        let on = if inline_list {
            sec_state(&cfg, uid, "inline")
        } else {
            sec_cmd_state(&cfg, uid, name)
        };
        body += &format!("{} <code>{}</code> - <em>{}</em>\n",
            if on { "✅" } else { "🚫" }, esc(name),
            if on {
                if ru { "разрешено" } else { "allowed" }
            } else if ru { "запрещено" } else { "denied" });
    }
    if pages > 1 {
        body += &format!("<em>{}/{pages}</em>", page + 1);
    }
    let text = format!(
        "{} <b>{} {uid}</b>\n<blockquote>{}</blockquote>",
        if inline_list { "📋" } else { "🔐" },
        if inline_list {
            if ru { "Inline-команды для" } else { "Inline commands for" }
        } else if ru { "Команды для" } else { "Commands for" },
        body.trim_end(),
    );
    let mut rows: Vec<Vec<(String, String, String)>> = shown.iter().map(|name| {
        let on = if inline_list {
            sec_state(&cfg, uid, "inline")
        } else {
            sec_cmd_state(&cfg, uid, name)
        };
        vec![btn(
            &format!("{} {name}", if on { "✅" } else { "🚫" }),
            &format!("{}_{uid}_{name}", if inline_list { "sec_tinl" } else { "sec_tcmd" }),
            if on { "success" } else { "danger" },
        )]
    }).collect();
    let mut nav = Vec::new();
    if page > 0 {
        nav.push(btn("<", &format!("{}_{uid}_{}",
            if inline_list { "sec_inl" } else { "sec_cmds" }, page - 1), "primary"));
    }
    if page + 1 < pages {
        nav.push(btn(">", &format!("{}_{uid}_{}",
            if inline_list { "sec_inl" } else { "sec_cmds" }, page + 1), "primary"));
    }
    nav.push(btn(if ru { "← Назад" } else { "← Back" },
        &format!("sec_main_{uid}"), "primary"));
    rows.push(nav);
    (text, kb_rows(rows))
}

async fn sec_form_cmd(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    _prefix: &str,
    lang: &str,
) -> bool {
    // Target: explicit numeric ID / @username wins, else the
    // reply author (bare .sec on someone's message).
    let uid = match args.split_whitespace().next()
        .and_then(|tok| system::resolve_user_token(tok))
    {
        Some(uid) => Some(uid),
        None => reply_sender_id(msg).await,
    };
    let Some(uid) = uid else { return false };
    if bot_username(st).await.is_none() {
        return false; // system.rs text screen
    }
    let (text, kb) = sec_screen(uid, lang);
    let mut session = inline::FormSession::new(text)
        .with_owner(st.ctx.owner_id())
        .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
        .with_ttl(600)
        .with_keyboard(kb);
    session.data = json!({"system": "sec", "uid": uid});
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let sent = send_form(client, st, chat_id, session, None, false, true).await;
    if sent {
        if api_gate("DeleteMessages").is_ok() {
            let _ = msg.delete().await;
        }
        return true;
    }
    // Inline form did not deliver (bot not answering form_ queries):
    // keep the command message and show the config text instead of
    // deleting it and leaving a "Form not found" article behind.
    false
}

// ------------------------------------------------------------------- cfg
// config.py: menu -> kernel keys (16/page, 4 per row) / modules
// (filter all/core/user, 12/page, 4 per row, only modules WITH
// config) -> module keys (16/page, 4 per row). Key views are rich
// (edit_rich in the original); menu/list screens are plain inline
// articles. Edit/list/dict buttons are switch-inline `fcfg ...`
// queries carrying a cache key_id, exactly like the original.

fn cfg_kernel_keys() -> Vec<String> {
    let cfg = read_config_value();
    let mut keys: Vec<String> = cfg.as_object()
        .map(|o| o.keys().cloned().collect()).unwrap_or_default();
    keys.sort();
    keys
}

/// All modules that have config (schema defaults or stored values),
/// sorted; callback indices point into this list.
fn cfg_module_names() -> Vec<String> {
    let mut names: Vec<String> = system::SYSTEM_MODULES.iter()
        .map(|m| m.to_string())
        .filter(|m| system::cfg_module_has_config(m))
        .collect();
    for name in user_modules() {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            names.push(name);
        }
    }
    if !names.iter().any(|n| n == "Hotaru") {
        names.push("Hotaru".to_string());
    }
    names.sort();
    names
}

fn cfg_module_keys(module: &str) -> Vec<String> {
    system::cfg_module_keys_list(module)
}

fn cfg_sensitive(key: &str) -> bool {
    let cfg = system::load_config_json();
    system::is_sensitive_key(&cfg, key) || system::is_protected_config_key(key)
}

fn cfg_hidden(key: &str) -> bool {
    cfg_sensitive(key)
}

fn cfg_module_filter() -> String {
    read_config_value()
        .get("module_configs")
        .and_then(|m| m.get("config"))
        .and_then(|c| c.get("module_filter"))
        .and_then(Json::as_str)
        .filter(|f| matches!(*f, "all" | "core" | "user"))
        .unwrap_or("all")
        .to_string()
}

/// fcfg switch-inline key_id cache (config.py kernel.cache
/// `cfg_view_<id>` / `module_cfg_view_<id>`, ttl 86400): the switch
/// query shows only the id, the chosen handler resolves it back.
#[derive(Clone)]
struct CfgKeyRef {
    module: Option<String>,
    key: String,
    back_data: String,
}

static CFG_KEY_IDS: std::sync::Mutex<Option<HashMap<String, CfgKeyRef>>> =
    std::sync::Mutex::new(None);

fn cfg_keys_path() -> std::path::PathBuf {
    std::path::PathBuf::from(".rcub_cfg_keys.json")
}

fn cfg_keys_load(map: &mut HashMap<String, CfgKeyRef>) {
    if !map.is_empty() {
        return;
    }
    if let Ok(text) = std::fs::read_to_string(cfg_keys_path()) {
        if let Ok(Json::Object(pairs)) = serde_json::from_str::<Json>(&text) {
            for (id, v) in pairs {
                map.insert(id, CfgKeyRef {
                    module: v.get("module").and_then(Json::as_str)
                        .map(str::to_string),
                    key: v.get("key").and_then(Json::as_str)
                        .unwrap_or_default().to_string(),
                    back_data: v.get("back").and_then(Json::as_str)
                        .unwrap_or_default().to_string(),
                });
            }
        }
    }
}

fn cfg_keys_save(map: &HashMap<String, CfgKeyRef>) {
    let obj: serde_json::Map<String, Json> = map.iter().map(|(id, r)| {
        (id.clone(), json!({
            "module": r.module, "key": r.key, "back": r.back_data,
        }))
    }).collect();
    let path = cfg_keys_path();
    if std::fs::write(&path, Json::Object(obj).to_string()).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(
                &path, std::fs::Permissions::from_mode(0o600));
        }
    }
}

fn cfg_register_key_id(module: Option<&str>, key: &str, back_data: &str) -> String {
    let id = inline::random_hex(8);
    let mut guard = CFG_KEY_IDS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    cfg_keys_load(map);
    if map.len() > 4096 {
        map.clear();
    }
    map.insert(
        id.clone(),
        CfgKeyRef {
            module: module.map(str::to_string),
            key: key.to_string(),
            back_data: back_data.to_string(),
        },
    );
    cfg_keys_save(map);
    id
}

fn cfg_resolve_key_id(id: &str) -> Option<CfgKeyRef> {
    let mut guard = CFG_KEY_IDS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    cfg_keys_load(map);
    map.get(id).cloned()
}

/// Saved cfg key-view form messages (config.py InlineMessageManager
/// `msg_manager.save_event(key_id, event)`): key-view screen data
/// (`cfg_view_<idx>` / `cfg_mview_<midx>_<kidx>`, the same string a
/// fcfg confirm carries as back_data) -> inline_message_id of the
/// form showing that key. Without this, a switch-inline fcfg set
/// edited only the confirm article it arrived on and the cfg form
/// kept showing the old value until the user re-entered the key.
static CFG_FORM_MESSAGES: std::sync::Mutex<
    Option<HashMap<String, Vec<String>>>,
> = std::sync::Mutex::new(None);

fn cfg_remember_form_message(screen_data: &str, inline_id: &str) {
    // Reveal is the same key view/message as cfg_view_<idx>.
    let screen_data = match screen_data.strip_prefix("cfg_reveal_") {
        Some(idx) => format!("cfg_view_{idx}"),
        None => screen_data.to_string(),
    };
    if !(screen_data.starts_with("cfg_view_")
        || screen_data.starts_with("cfg_mview_"))
    {
        return;
    }
    let mut guard = CFG_FORM_MESSAGES.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() > 1024 {
        map.clear();
    }
    // Several messages can show the same key view (the original
    // form plus a chosen fcfg article turned into the form); all
    // of them are redrawn on the next set, newest last, capped.
    let ids = map.entry(screen_data).or_default();
    ids.retain(|id| id != inline_id);
    ids.push(inline_id.to_string());
    if ids.len() > 4 {
        ids.remove(0);
    }
}

fn cfg_saved_form_messages(screen_data: &str) -> Vec<String> {
    CFG_FORM_MESSAGES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(screen_data).cloned())
        .unwrap_or_default()
}

fn cfg_forget_form_message(screen_data: &str) {
    if let Some(map) = CFG_FORM_MESSAGES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
    {
        map.remove(screen_data);
    }
}

/// Button label guard: full key/module name, cut only at
/// Telegram's own 64-char inline-button text limit (the old
/// 12/15-char cuts hid real key names for no reason).
fn cfg_truncate(text: &str, max: usize) -> String {
    if text.chars().count() > max {
        format!("{}...", text.chars().take(max - 3).collect::<String>())
    } else {
        text.to_string()
    }
}

/// (text, keyboard, rich) for one cfg screen. Rich screens are the
/// key views (config.py `edit_rich`); the rest are plain articles.
fn cfg_screen(data: &str, prefix: &str, lang: &str)
    -> Option<(String, inline::InlineKeyboard, bool)>
{
    let _ = prefix;
    let ru = lang == "ru";
    let close = vec![btn("❌ Close", "cfg_close", "danger")];
    if data == "cfg_menu" || data == "cfg_menu_init" {
        // Inline menu (cfg command) uses 📋, back-to-menu callback 🧬.
        let emoji = if data == "cfg_menu_init" {
            tg("5431736674147114227", "📋")
        } else {
            tg("5404451992456156919", "🧬")
        };
        let text = format!(
            "{emoji} <b>{}</b>\n{}",
            if ru { "Меню конфига" } else { "Config Menu" },
            if ru { "Выберите раздел:" } else { "Choose configuration section:" },
        );
        return Some((text, kb_rows(vec![
            vec![
                btn(if ru { "🪄 Конфиг ядра" } else { "🪄 Kernel Config" },
                    "cfg_kernel_0", "primary"),
                btn(if ru { "🚂 Конфиг модулей" } else { "🚂 Modules Config" },
                    "cfg_modules_0", "primary"),
            ],
            close,
        ]), false));
    }
    if let Some(page) = data.strip_prefix("cfg_kernel_").and_then(|n| n.parse::<usize>().ok()) {
        let keys = cfg_kernel_keys();
        let per = 16usize;
        let pages = keys.len().div_ceil(per).max(1);
        let page = page.min(pages - 1);
        let text = format!(
            "{} <b>{}</b>\n{} {} <b>{}/{pages}</b> ({} {})",
            tg("5334673106202010226", "✏️"),
            if ru { "Конфиг ядра" } else { "Kernel Config" },
            tg("5433982607035474385", "📰"),
            if ru { "Страница" } else { "Page" },
            page + 1, keys.len(),
            if ru { "ключей" } else { "keys" },
        );
        let mut rows: Vec<Vec<(String, String, String)>> = keys
            .iter().enumerate().skip(page * per).take(per)
            .collect::<Vec<_>>().chunks(4)
            .map(|chunk| chunk.iter().map(|(i, key)| {
                btn(&cfg_truncate(key, 64), &format!("cfg_view_{i}"), "")
            }).collect())
            .collect();
        let mut nav = Vec::new();
        if page > 0 {
            nav.push(btn("⬅️", &format!("cfg_kernel_{}", page - 1), ""));
        }
        if page + 1 < pages {
            nav.push(btn("➡️", &format!("cfg_kernel_{}", page + 1), ""));
        }
        nav.push(btn(if ru { "🔙 Меню" } else { "🔙 Menu" }, "cfg_menu", ""));
        rows.push(nav);
        rows.push(close);
        return Some((text, kb_rows(rows), false));
    }
    if let Some(page) = data.strip_prefix("cfg_modules_").and_then(|n| n.parse::<usize>().ok()) {
        let names = cfg_module_names();
        let filter = cfg_module_filter();
        let filtered: Vec<(usize, &String)> = names
            .iter()
            .enumerate()
            .filter(|(_, name)| match filter.as_str() {
                "core" => system::SYSTEM_MODULES.contains(&name.as_str()),
                "user" => !system::SYSTEM_MODULES.contains(&name.as_str()),
                _ => true,
            })
            .collect();
        let per = 12usize;
        let pages = filtered.len().div_ceil(per).max(1);
        let page = page.min(pages - 1);
        let text = format!(
            "{} <b>{}</b>\n{} {} <b>{}/{pages}</b> ({} {})",
            tg("5359785904535774578", "🧩"),
            if ru { "Конфиг модулей" } else { "Modules Config" },
            tg("5433982607035474385", "📰"),
            if ru { "Страница" } else { "Page" },
            page + 1, filtered.len(),
            if ru { "модулей" } else { "modules" },
        );
        let filter_row: Vec<(String, String, String)> = [
            ("all", if ru { "🗂 Все" } else { "🗂 All" }),
            ("core", if ru { "🛰 Системные" } else { "🛰 Core" }),
            ("user", if ru { "🎯 Пользовательские" } else { "🎯 User" }),
        ]
        .iter()
        .map(|(value, label)| {
            let label = if *value == filter {
                format!("✅ {label}")
            } else {
                label.to_string()
            };
            btn(&label, &format!("cfg_mfilter_{value}"), "")
        })
        .collect();
        let mut rows: Vec<Vec<(String, String, String)>> = vec![filter_row];
        rows.extend(
            filtered
                .iter()
                .skip(page * per)
                .take(per)
                .collect::<Vec<_>>()
                .chunks(4)
                .map(|chunk| {
                    chunk
                        .iter()
                        .map(|(i, name)| {
                            btn(&cfg_truncate(name, 64), &format!("cfg_mod_{i}"), "")
                        })
                        .collect()
                }),
        );
        let mut nav = Vec::new();
        if page > 0 {
            nav.push(btn("⬅️", &format!("cfg_modules_{}", page - 1), ""));
        }
        if page + 1 < pages {
            nav.push(btn("➡️", &format!("cfg_modules_{}", page + 1), ""));
        }
        nav.push(btn(if ru { "🔙 Меню" } else { "🔙 Menu" }, "cfg_menu", ""));
        rows.push(nav);
        rows.push(close);
        return Some((text, kb_rows(rows), false));
    }
    // Kernel key view (rich) + reveal variant (plain, original edit).
    let kernel_view = data
        .strip_prefix("cfg_view_")
        .and_then(|n| n.parse::<usize>().ok())
        .map(|idx| (idx, false))
        .or_else(|| {
            data.strip_prefix("cfg_reveal_")
                .and_then(|n| n.parse::<usize>().ok())
                .map(|idx| (idx, true))
        });
    if let Some((idx, reveal)) = kernel_view {
        let keys = cfg_kernel_keys();
        let key = keys.get(idx)?;
        let text = system::cfg_key_text(None, key, reveal, lang).unwrap_or_default();
        let cfg = read_config_value();
        let value = cfg.get(key).cloned().unwrap_or(Json::Null);
        let back_data = format!("cfg_view_{idx}");
        let key_id = cfg_register_key_id(None, key, &back_data);
        let sensitive = system::is_protected_config_key(key);
        let hidden = cfg_hidden(key);
        let mut kb = inline::InlineKeyboard::new();
        if let Some(b) = value.as_bool() {
            kb = kb.row(vec![inline::InlineButton::callback(
                if b {
                    if ru { "❌ Установить false" } else { "❌ Set false" }
                } else if ru { "✅ Установить true" } else { "✅ Set true" },
                format!("cfg_bool_{idx}"),
            ).with_style(if b {
                inline::ButtonStyle::Danger
            } else {
                inline::ButtonStyle::Success
            })]);
        } else if !value.is_object() && (!hidden || !sensitive) {
            kb = kb.row(vec![switch_btn(
                if ru { "✏️ Изменить" } else { "✏️ Edit" },
                &format!("fcfg set {key_id} "), "primary")]);
        }
        // Long value by plain message: switch-inline queries are
        // Telegram-capped at ~256 chars, so a long HTML value
        // (info_custom_text) cannot go through Edit at all. This
        // button arms a pending capture; the owner's next own
        // message in the chat becomes the value whole.
        if !value.is_boolean() && !sensitive {
            kb = kb.row(vec![inline::InlineButton::callback(
                if ru {
                    "📝 Длинное значение сообщением"
                } else {
                    "📝 Long value by message"
                },
                format!("cfg_long_{idx}"),
            ).with_style(inline::ButtonStyle::Primary)]);
        }
        // List/dict operation buttons (config.py _append_kernel_list_dict_buttons).
        if value.is_array() || value.is_object() {
            let kind = if value.is_array() { "list" } else { "dict" };
            for (label_ru, label_en, op, style) in [
                ("📝 Добавить в список", "📝 Add to list", "add", "success"),
                ("🗑️ Удалить из списка", "🗑️ Remove from list", "del", "danger"),
                ("✏️ Изменить элемент списка", "✏️ Edit list element", "set", "primary"),
            ] {
                let (label_ru, label_en) = if kind == "dict" {
                    match op {
                        "add" => ("🔑 Добавить в словарь", "🔑 Add to dict"),
                        "del" => ("🗑️ Удалить ключ словаря", "🗑️ Remove dict key"),
                        _ => ("✏️ Изменить значение словаря", "✏️ Edit dict value"),
                    }
                } else {
                    (label_ru, label_en)
                };
                let query = if op == "del" {
                    format!("fcfg {kind} del {key_id}")
                } else {
                    format!("fcfg {kind} {op} {key_id} ")
                };
                kb = kb.row(vec![switch_btn(
                    if ru { label_ru } else { label_en }, &query, style)]);
            }
            // Same long-by-message capture for list/dict add/set
            // (del needs no long input, switch-inline stays).
            if !sensitive {
                kb = kb.row(vec![
                    inline::InlineButton::callback(
                        if ru { "📝➕ сообщением" } else { "📝➕ by message" },
                        format!("cfg_llong_add_{idx}"),
                    ).with_style(inline::ButtonStyle::Success),
                    inline::InlineButton::callback(
                        if ru { "📝✏️ сообщением" } else { "📝✏️ by message" },
                        format!("cfg_llong_set_{idx}"),
                    ).with_style(inline::ButtonStyle::Primary),
                ]);
            }
        }
        if !sensitive {
            kb = kb.row(vec![inline::InlineButton::callback(
                if ru { "🗑️ Удалить" } else { "🗑️ Delete" },
                format!("cfg_del_{idx}"),
            ).with_style(inline::ButtonStyle::Danger)]);
        }
        if hidden && !sensitive && !reveal {
            kb = kb.row(vec![inline::InlineButton::callback(
                if ru { "👁️ Показать" } else { "👁️ Reveal" },
                format!("cfg_reveal_{idx}"),
            ).with_style(inline::ButtonStyle::Primary)]);
        }
        kb = kb.row(vec![
            inline::InlineButton::callback(
                if ru { "🔙 Назад" } else { "🔙 Back" },
                format!("cfg_kernel_{}", idx / 16)),
            inline::InlineButton::callback(
                "🔄",
                if reveal {
                    format!("cfg_reveal_{idx}")
                } else {
                    format!("cfg_view_{idx}")
                }),
        ]).row(vec![inline::InlineButton::callback("❌ Close", "cfg_close")
            .with_style(inline::ButtonStyle::Danger)]);
        return Some((text, kb, !reveal));
    }
    // Module key list: cfg_mod_<idx> (page 0) / cfg_modpage_<idx>_<page>.
    let module_page = data
        .strip_prefix("cfg_mod_")
        .and_then(|n| n.parse::<usize>().ok())
        .map(|idx| (idx, 0usize))
        .or_else(|| {
            let rest = data.strip_prefix("cfg_modpage_")?;
            let (idx, page) = rest.split_once('_')?;
            Some((idx.parse().ok()?, page.parse().ok()?))
        });
    if let Some((idx, page)) = module_page {
        let names = cfg_module_names();
        let module = names.get(idx)?;
        let keys = cfg_module_keys(module);
        let per = 16usize;
        let pages = keys.len().div_ceil(per).max(1);
        let page = page.min(pages - 1);
        let text = format!(
            "{} <b>{}:</b> <code>{}</code>\n{} {} <b>{}/{pages}</b> ({} {})",
            tg("5359785904535774578", "🧩"),
            if ru { "Модуль" } else { "Module" },
            esc(module),
            tg("5433982607035474385", "📰"),
            if ru { "Страница" } else { "Page" },
            page + 1, keys.len(),
            if ru { "ключей" } else { "keys" },
        );
        let mut rows: Vec<Vec<(String, String, String)>> = keys
            .iter()
            .enumerate()
            .skip(page * per)
            .take(per)
            .collect::<Vec<_>>()
            .chunks(4)
            .map(|chunk| {
                chunk
                    .iter()
                    .map(|(i, key)| {
                        btn(&cfg_truncate(key, 64), &format!("cfg_mview_{idx}_{i}"), "")
                    })
                    .collect()
            })
            .collect();
        let mut nav = Vec::new();
        if page > 0 {
            nav.push(btn("⬅️", &format!("cfg_modpage_{idx}_{}", page - 1), ""));
        }
        if page + 1 < pages {
            nav.push(btn("➡️", &format!("cfg_modpage_{idx}_{}", page + 1), ""));
        }
        nav.push(btn(
            if ru { "🔙 Модули" } else { "🔙 Modules" },
            "cfg_modules_0",
            "",
        ));
        rows.push(nav);
        rows.push(close);
        return Some((text, kb_rows(rows), false));
    }
    if let Some(rest) = data.strip_prefix("cfg_mview_") {
        let (midx, kidx) = rest.split_once('_')?;
        let midx: usize = midx.parse().ok()?;
        let kidx: usize = kidx.parse().ok()?;
        let names = cfg_module_names();
        let module = names.get(midx)?;
        let keys = cfg_module_keys(module);
        let key = keys.get(kidx)?;
        let text = system::cfg_key_text(Some(module), key, false, lang)
            .unwrap_or_default();
        let value: Json = system::cfg_module_key_value(module, key)
            .and_then(|v| serde_json::from_str(&v.stringify()).ok())
            .unwrap_or(Json::Null);
        let back_data = format!("cfg_mview_{midx}_{kidx}");
        let key_id = cfg_register_key_id(Some(module), key, &back_data);
        let mut kb = inline::InlineKeyboard::new();
        if let Some(b) = value.as_bool() {
            kb = kb.row(vec![inline::InlineButton::callback(
                if b {
                    if ru { "❌ Установить false" } else { "❌ Set false" }
                } else if ru { "✅ Установить true" } else { "✅ Set true" },
                format!("cfg_mbool_{midx}_{kidx}"),
            ).with_style(if b {
                inline::ButtonStyle::Danger
            } else {
                inline::ButtonStyle::Success
            })]);
        } else if !value.is_object() {
            kb = kb.row(vec![switch_btn(
                if ru { "✏️ Изменить" } else { "✏️ Edit" },
                &format!("fcfg module {module} set {key_id} "), "primary")]);
        }
        if !value.is_boolean() {
            kb = kb.row(vec![inline::InlineButton::callback(
                if ru {
                    "📝 Длинное значение сообщением"
                } else {
                    "📝 Long value by message"
                },
                format!("cfg_mlong_{midx}_{kidx}"),
            ).with_style(inline::ButtonStyle::Primary)]);
        }
        if value.is_array() || value.is_object() {
            let kind = if value.is_array() { "list" } else { "dict" };
            for (label_ru, label_en, op, style) in [
                ("📝 Добавить в список", "📝 Add to list", "add", "success"),
                ("🗑️ Удалить из списка", "🗑️ Remove from list", "del", "danger"),
                ("✏️ Изменить элемент списка", "✏️ Edit list element", "set", "primary"),
            ] {
                let (label_ru, label_en) = if kind == "dict" {
                    match op {
                        "add" => ("🔑 Добавить в словарь", "🔑 Add to dict"),
                        "del" => ("🗑️ Удалить ключ словаря", "🗑️ Remove dict key"),
                        _ => ("✏️ Изменить значение словаря", "✏️ Edit dict value"),
                    }
                } else {
                    (label_ru, label_en)
                };
                let query = if op == "del" {
                    format!("fcfg module {module} {kind} del {key_id}")
                } else {
                    format!("fcfg module {module} {kind} {op} {key_id} ")
                };
                kb = kb.row(vec![switch_btn(
                    if ru { label_ru } else { label_en }, &query, style)]);
            }
            {
                kb = kb.row(vec![
                    inline::InlineButton::callback(
                        if ru { "📝➕ сообщением" } else { "📝➕ by message" },
                        format!("cfg_mllong_add_{midx}_{kidx}"),
                    ).with_style(inline::ButtonStyle::Success),
                    inline::InlineButton::callback(
                        if ru { "📝✏️ сообщением" } else { "📝✏️ by message" },
                        format!("cfg_mllong_set_{midx}_{kidx}"),
                    ).with_style(inline::ButtonStyle::Primary),
                ]);
            }
        }
        // Reset-to-default when a schema default differs (config.py).
        if let Some((_, default_raw)) = system::module_config_defaults(module)
            .into_iter()
            .find(|(k, _)| k == key)
        {
            let default: Json =
                serde_json::from_str(&system::parse_config_value(default_raw).stringify())
                    .unwrap_or(Json::Null);
            if value != default {
                kb = kb.row(vec![inline::InlineButton::callback(
                    if ru { "♻️ Сбросить на default" } else { "♻️ Reset to default" },
                    format!("cfg_mreset_{midx}_{kidx}"),
                ).with_style(inline::ButtonStyle::Danger)]);
            }
        }
        kb = kb.row(vec![
            inline::InlineButton::callback(
                if ru { "🔙 Назад" } else { "🔙 Back" },
                format!("cfg_modpage_{midx}_{}", kidx / 16)),
            inline::InlineButton::callback("🔄", format!("cfg_mview_{midx}_{kidx}")),
        ]).row(vec![inline::InlineButton::callback("❌ Close", "cfg_close")
            .with_style(inline::ButtonStyle::Danger)]);
        return Some((text, kb, true));
    }
    None
}

/// config.py cfg_handler: bare -> menu, `-k [key]` -> kernel page/key,
/// `<module> [key]` -> module page/key. Not-found cases edit the
/// command message with the original plain text. Returns false only
/// when the form could not be delivered (plain fallback then runs).
async fn cfg_form_cmd(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    lang: &str,
) -> bool {
    let ru = lang == "ru";
    let tokens: Vec<&str> = args.split_whitespace().collect();
    let screen_data: String = if tokens.is_empty() {
        "cfg_menu_init".to_string()
    } else if matches!(tokens[0], "-k" | "--kernel") {
        if tokens.len() == 1 {
            "cfg_kernel_0".to_string()
        } else {
            let key = tokens[1];
            match cfg_kernel_keys().iter()
                .position(|k| k.eq_ignore_ascii_case(key)) {
                Some(idx) => format!("cfg_view_{idx}"),
                None => {
                    edit(msg, &format!(
                        "{} <b>{}</b>: <code>{}</code>",
                        tg("5359741159566484212", "🗳"),
                        if ru { "Не найден" } else { "Not found" },
                        esc(key),
                    )).await;
                    return true;
                }
            }
        }
    } else {
        let module = tokens[0];
        let names = cfg_module_names();
        match names.iter().position(|n| n.eq_ignore_ascii_case(module)) {
            None => {
                edit(msg, if ru {
                    "❌ У модуля нет конфига"
                } else {
                    "❌ Module has no config"
                }).await;
                return true;
            }
            Some(midx) => {
                if tokens.len() == 1 {
                    format!("cfg_mod_{midx}")
                } else {
                    let key = tokens[1];
                    match cfg_module_keys(&names[midx]).iter()
                        .position(|k| k.eq_ignore_ascii_case(key)) {
                        Some(kidx) => format!("cfg_mview_{midx}_{kidx}"),
                        None => {
                            edit(msg, if ru {
                                "❌ Не найдено в конфиге модуля"
                            } else {
                                "❌ Not found in module config"
                            }).await;
                            return true;
                        }
                    }
                }
            }
        }
    };
    if bot_username(st).await.is_none() {
        eprintln!(" [cfg] inline bot not configured, plain fallback");
        return false;
    }
    let prefix = st.cfg.lock().await.command_prefix.clone();
    let Some((text, kb, rich)) = cfg_screen(&screen_data, &prefix, lang) else {
        eprintln!(" [cfg] no screen for {screen_data}, plain fallback");
        return false;
    };
    let mut session = if rich {
        inline::FormSession::rich(text.clone())
    } else {
        inline::FormSession::new(text.clone())
    }
    .with_owner(st.ctx.owner_id())
    .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
    .with_ttl(900)
    .with_keyboard(kb.clone());
    session.data = json!({"system": "cfg"});
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let (sent, form_id) = send_form_id(client, st, chat_id, session, None, false, true).await;
    if sent {
        if rich {
            // Key views are rich in the original (edit_rich).
            let rx = st.inline_shared.forms.wait_inline_id(&form_id);
            if let Ok(Ok(inline_id)) =
                tokio::time::timeout(Duration::from_secs(5), rx).await
            {
                // msg_manager.save_event: a later fcfg set edits
                // THIS form message with the live value.
                cfg_remember_form_message(&screen_data, &inline_id);
                rich_edit_inline(st, &inline_id, &text, &kb).await;
            }
        }
        if api_gate("DeleteMessages").is_ok() {
            let _ = msg.delete().await;
        }
        return true;
    }
    false
}


// ---------------------------------------------------------------- terminal
// terminal.py: per-(chat,slot) processes, streaming edits (plain design
// or rich card), stdin/exit/next buttons on the inline form (ttl 3600),
// rich_mode/rich_direct card with stop button, background notification,
// output_file. Without an inline bot the command message itself streams.

#[derive(Clone)]
enum TermTarget {
    Msg(Message),
    Form { token: String, inline_id: String },
    RichForm { inline_id: String },
    RichDirect { msg: Message },
}

struct TermSlot {
    cmd: String,
    slot: String,
    chat_id: i64,
    started: Instant,
    ended: std::sync::Mutex<Option<Instant>>,
    cfg: system::TermCfg,
    pid: u32,
    background: bool,
    guest: bool,
    stdout: std::sync::Mutex<String>,
    stderr: std::sync::Mutex<String>,
    exit: std::sync::Mutex<Option<i32>>,
    done: std::sync::Mutex<bool>,
    stdin_tx: tokio::sync::mpsc::UnboundedSender<String>,
    kill: tokio::sync::Notify,
    target: tokio::sync::Mutex<Option<TermTarget>>,
    rich_cap_i: std::sync::Mutex<usize>,
    rich_off: std::sync::Mutex<bool>,
}

impl TermSlot {
    fn elapsed(&self) -> f64 {
        self.ended.lock().unwrap().unwrap_or_else(Instant::now)
            .duration_since(self.started).as_secs_f64()
    }
    fn cap(&self) -> usize {
        let caps = self.cfg.caps();
        caps[(*self.rich_cap_i.lock().unwrap()).min(caps.len() - 1)]
    }
    fn lower_cap(&self) -> bool {
        let caps = self.cfg.caps();
        let mut i = self.rich_cap_i.lock().unwrap();
        if *i + 1 >= caps.len() {
            return false;
        }
        let size = self.stdout.lock().unwrap().chars().count()
            .max(self.stderr.lock().unwrap().chars().count());
        if size <= caps[*i + 1] {
            return false;
        }
        *i += 1;
        true
    }
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
                continue;
            }
        }
        if c != '\r' {
            out.push(c);
        }
    }
    out
}

fn tail_chars(text: &str, n: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(n)).collect()
}

fn term_hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

fn term_unhex(s: &str) -> Option<String> {
    let bytes: Vec<u8> = (0..s.len()).step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok()
}

fn term_render(slot: &TermSlot, lang: &str) -> String {
    system::term_plain_render(
        &slot.cmd,
        &slot.slot,
        &slot.stdout.lock().unwrap().clone(),
        &slot.stderr.lock().unwrap().clone(),
        *slot.exit.lock().unwrap(),
        slot.elapsed(),
        Some(slot.pid),
        lang,
        &slot.cfg,
    )
}

fn term_rich_render(slot: &TermSlot, lang: &str, badges: bool) -> String {
    system::term_rich_render(
        &slot.cmd,
        &slot.slot,
        &slot.stdout.lock().unwrap().clone(),
        &slot.stderr.lock().unwrap().clone(),
        *slot.exit.lock().unwrap(),
        slot.elapsed(),
        Some(slot.pid),
        slot.background,
        badges,
        slot.cap(),
        lang,
        &slot.cfg,
    )
}

fn term_keyboard(slot: &TermSlot, lang: &str) -> inline::InlineKeyboard {
    let done = *slot.done.lock().unwrap();
    let stdin = switch_btn(
        &format!("✏️ {}", system::term_str(lang, "input_button")),
        &format!("term_stdin {} {} ", slot.chat_id, term_hex(&slot.slot)),
        "",
    );
    let second = if done {
        switch_btn(
            &format!("⏭ {}", system::term_str(lang, "next_command_button")),
            &format!("term_next {} {} ", slot.chat_id, term_hex(&slot.slot)),
            "",
        )
    } else {
        inline::InlineButton::callback(
            format!("🛑 {}", system::term_str(lang, "stop_button")),
            format!("term_exit_{}_{}", slot.chat_id, term_hex(&slot.slot)),
        )
    };
    inline::InlineKeyboard::new().row(vec![stdin, second])
}

/// Rich card keyboard: only the stop button while running
/// (_rich_markup); the final card has no buttons.
fn term_rich_keyboard(slot: &TermSlot, lang: &str) -> inline::InlineKeyboard {
    if *slot.done.lock().unwrap() {
        return inline::InlineKeyboard::new();
    }
    inline::InlineKeyboard::new().row(vec![
        inline::InlineButton::callback(
            system::term_str(lang, "stop_button").to_string(),
            format!("term_exit_{}_{}", slot.chat_id, term_hex(&slot.slot)),
        ),
    ])
}

async fn rich_edit_msg(st: &Arc<State>, msg: &Message, html: &str) -> bool {
    rich_edit_msg_files(st, msg, html, &[]).await
}

async fn rich_edit_msg_files(
    st: &Arc<State>,
    msg: &Message,
    html: &str,
    files: &[Json],
) -> bool {
    let action = json!({"rich": {"rich_html": html, "files": files}});
    let Ok((rich, fallback)) = build_rich(&st.client, &st.ctx, &action, &[]).await
    else {
        return false;
    };
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let Ok(peer_ref) = resolve_peer_ref(
        &st.client, &st.ctx.session, &json!({"chat_id": chat_id})).await
    else {
        return false;
    };
    let peer: grammers_tl_types::enums::InputPeer = peer_ref.into();
    api_gate("EditMessage").is_ok()
        && inline::mtproto_edit_rich_message(
            &st.client, peer, msg.id(), rich, &fallback, None,
        ).await.is_ok()
}

async fn term_edit(st: &Arc<State>, slot: &TermSlot, lang: &str) {
    let target = slot.target.lock().await.clone();
    let Some(target) = target else { return };
    match target {
        TermTarget::Msg(msg) => {
            edit(&msg, &term_render(slot, lang)).await;
        }
        TermTarget::Form { token, inline_id } => {
            let bot = inline::BotApiClient::new(token);
            let kb = term_keyboard(slot, lang);
            let _ = bot.edit_message_text(
                &inline::EditTarget::InlineMessage(inline_id),
                &term_render(slot, lang), Some("HTML"), Some(&kb),
            ).await;
        }
        TermTarget::RichForm { inline_id } => {
            let kb = term_rich_keyboard(slot, lang);
            if rich_edit_inline(st, &inline_id,
                                &term_rich_render(slot, lang, true),
                                &kb).await
            {
                return;
            }
            // Telegram refused the card: retry with less output, then
            // plain-emoji, then fall back to the plain design.
            if slot.lower_cap()
                && rich_edit_inline(st, &inline_id,
                                    &term_rich_render(slot, lang, true),
                                    &kb).await
            {
                return;
            }
            *slot.rich_off.lock().unwrap() = true;
            if let Some(token) = st.cfg.lock().await.inline_bot_token.clone() {
                *slot.target.lock().await =
                    Some(TermTarget::Form { token, inline_id });
                Box::pin(term_edit(st, slot, lang)).await;
            }
        }
        TermTarget::RichDirect { msg } => {
            // Badges first, plain <code> badges when refused.
            if rich_edit_msg(st, &msg, &term_rich_render(slot, lang, true)).await
                || rich_edit_msg(st, &msg, &term_rich_render(slot, lang, false)).await
            {
                return;
            }
            if slot.lower_cap()
                && rich_edit_msg(st, &msg, &term_rich_render(slot, lang, false)).await
            {
                return;
            }
            *slot.rich_off.lock().unwrap() = true;
            *slot.target.lock().await = Some(TermTarget::Msg(msg));
            Box::pin(term_edit(st, slot, lang)).await;
        }
    }
}

fn term_config() -> Json {
    read_config_value().get("module_configs")
        .and_then(|m| m.get("terminal"))
        .cloned().unwrap_or_else(|| json!({}))
}

/// "[@slot] [-q] [-b] command" (terminal.py _parse_slot + flags; -b
/// only when the background config is on, a bare flag is the command).
fn parse_term_args(args: &str, background_enabled: bool)
    -> (String, bool, bool, String)
{
    let (slot, mut cmd) = system::parse_slot(args);
    let (mut background, mut quiet) = (false, false);
    loop {
        if let Some(rest) = cmd.strip_prefix("-q ") {
            quiet = true;
            cmd = rest.to_string();
        } else if background_enabled {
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

async fn term_spawn(
    st: &Arc<State>,
    chat_id: i64,
    slot_name: &str,
    cmd: &str,
    quiet: bool,
    background: bool,
    lang: &str,
) -> Result<Arc<TermSlot>, String> {
    term_spawn_guest(st, chat_id, slot_name, cmd, quiet, background, lang, false).await
}

#[allow(clippy::too_many_arguments)]
async fn term_spawn_guest(
    st: &Arc<State>,
    chat_id: i64,
    slot_name: &str,
    cmd: &str,
    _quiet: bool,
    background: bool,
    lang: &str,
    guest: bool,
) -> Result<Arc<TermSlot>, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let cfg = system::term_cfg();
    let mut command = tokio::process::Command::new(cfg.shell_path());
    command
        .args(system::split_args(&cfg.args))
        .arg(cmd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(false);
    if !cfg.cwd.is_empty() {
        command.current_dir(&cfg.cwd);
    }
    for pair in system::split_args(&cfg.env_extra) {
        if let Some((k, v)) = pair.split_once('=') {
            command.env(k, v);
        }
    }
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let pid = child.id().unwrap_or(0);
    let (stdin_tx, mut stdin_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let slot = Arc::new(TermSlot {
        cmd: cmd.to_string(),
        slot: slot_name.to_string(),
        chat_id,
        started: Instant::now(),
        ended: std::sync::Mutex::new(None),
        cfg: cfg.clone(),
        pid,
        background,
        guest,
        stdout: std::sync::Mutex::new(String::new()),
        stderr: std::sync::Mutex::new(String::new()),
        exit: std::sync::Mutex::new(None),
        done: std::sync::Mutex::new(false),
        stdin_tx,
        kill: tokio::sync::Notify::new(),
        target: tokio::sync::Mutex::new(None),
        rich_cap_i: std::sync::Mutex::new(0),
        rich_off: std::sync::Mutex::new(false),
    });
    if cfg.stdin_eof {
        drop(child.stdin.take());
    } else if let Some(mut stdin) = child.stdin.take() {
        tokio::spawn(async move {
            while let Some(line) = stdin_rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err()
                    || stdin.write_all(b"\n").await.is_err()
                    || stdin.flush().await.is_err()
                {
                    break;
                }
            }
        });
    }
    macro_rules! reader {
        ($pipe:expr, $is_err:expr) => {{
            let slot = Arc::clone(&slot);
            let mut pipe = $pipe;
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                loop {
                    match pipe.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let text = String::from_utf8_lossy(&buf[..n]).to_string();
                            let mut guard = if $is_err {
                                slot.stderr.lock().unwrap()
                            } else {
                                slot.stdout.lock().unwrap()
                            };
                            guard.push_str(&text);
                            // Keep the whole output for output_file/rich
                            // caps; only guard against runaway memory.
                            if guard.len() > 1_048_576 {
                                let cut = guard.len() - 1_048_576;
                                let cut = (cut..guard.len())
                                    .find(|i| guard.is_char_boundary(*i))
                                    .unwrap_or(guard.len());
                                guard.drain(..cut);
                            }
                        }
                    }
                }
            });
        }};
    }
    if let Some(stdout) = child.stdout.take() {
        reader!(stdout, false);
    }
    if let Some(stderr) = child.stderr.take() {
        reader!(stderr, true);
    }
    {
        let mut slots = st.term_slots.lock().await;
        slots.insert((chat_id, slot_name.to_string()), Arc::clone(&slot));
    }
    // Edit loop: stream on new output (update_interval poll,
    // min_edit_interval throttle, edit_on_newline_only), SIGTERM
    // group -> 1 s -> SIGKILL group on kill; timeout kills the process.
    let st2 = Arc::clone(st);
    let slot2 = Arc::clone(&slot);
    let lang = lang.to_string();
    tokio::spawn(async move {
        let deadline = if cfg.timeout > 0 {
            Some(Instant::now() + Duration::from_secs(cfg.timeout))
        } else {
            None
        };
        let poll = Duration::from_millis(100);
        let min_edit = Duration::from_secs_f64(cfg.min_edit_interval.max(0.0));
        let mut last_edit = Instant::now() - Duration::from_secs(2);
        let mut last_lens = (0usize, 0usize);
        let mut prev_stdout_len = 0usize;
        let status = loop {
            tokio::select! {
                status = child.wait() => break status.ok(),
                _ = slot2.kill.notified() => {
                    term_kill_group(pid, &slot2).await;
                    break child.wait().await.ok();
                }
                _ = tokio::time::sleep(poll) => {
                    if deadline.map(|d| Instant::now() >= d).unwrap_or(false) {
                        let _ = child.kill().await;
                        break child.wait().await.ok();
                    }
                    if background || slot2.target.lock().await.is_none() {
                        continue;
                    }
                    let lens = (
                        slot2.stdout.lock().unwrap().len(),
                        slot2.stderr.lock().unwrap().len(),
                    );
                    if lens == last_lens {
                        continue;
                    }
                    if cfg.edit_on_newline_only {
                        let new_has_nl = slot2.stdout.lock().unwrap()
                            [prev_stdout_len.min(lens.0)..].contains('\n');
                        if !new_has_nl {
                            continue;
                        }
                    }
                    prev_stdout_len = lens.0;
                    if last_edit.elapsed() < min_edit {
                        continue;
                    }
                    last_lens = lens;
                    last_edit = Instant::now();
                    term_edit(&st2, &slot2, &lang).await;
                }
            }
        };
        // Let readers drain the final chunk.
        tokio::time::sleep(Duration::from_millis(150)).await;
        *slot2.ended.lock().unwrap() = Some(Instant::now());
        *slot2.exit.lock().unwrap() = Some(
            status.map(|s| system::exit_code_of(&s)).unwrap_or(-1));
        *slot2.done.lock().unwrap() = true;
        term_edit(&st2, &slot2, &lang).await;
        term_after_final(&st2, &slot2, &lang).await;
    });
    Ok(slot)
}

/// _after_final: output_file attachment + background notification.
async fn term_after_final(st: &Arc<State>, slot: &Arc<TermSlot>, lang: &str) {
    let cfg = &slot.cfg;
    if cfg.output_file && !slot.guest {
        let out = system::term_apply_filters(
            &slot.stdout.lock().unwrap().clone(), cfg);
        let err = system::term_apply_filters(
            &slot.stderr.lock().unwrap().clone(), cfg);
        let cap = if *slot.rich_off.lock().unwrap() || !cfg.rich_mode {
            2000
        } else {
            slot.cap()
        };
        if out.chars().count() > cap || err.chars().count() > cap {
            let body = if err.trim().is_empty() {
                out
            } else {
                format!("{out}\n--- stderr ---\n{err}")
            };
            let name = format!("terminal_{}_{}.txt",
                slot.slot,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs()).unwrap_or(0));
            let path = std::env::temp_dir().join(&name);
            if std::fs::write(&path, body).is_ok() {
                let caption = format!("$ {}",
                    slot.cmd.chars().take(200).collect::<String>());
                if let Ok(uploaded) = st.client.upload_file(&path).await {
                    if let Ok(peer_ref) = resolve_peer_ref(
                        &st.client, &st.ctx.session,
                        &json!({"chat_id": slot.chat_id})).await
                    {
                        let input = InputMessage::new()
                            .text(caption).document(uploaded);
                        let _ = st.client.send_message(peer_ref, input).await;
                    }
                }
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    if slot.background && !slot.guest {
        term_notify_background(st, slot, lang).await;
    }
}

/// _notify_background: rich card reply with a jump button, plain
/// fallback text exactly like the original.
async fn term_notify_background(st: &Arc<State>, slot: &Arc<TermSlot>, lang: &str) {
    let code = slot.exit.lock().unwrap().unwrap_or(-1);
    let ok = code == 0;
    let word = system::term_label(lang, if ok { "done" } else { "failed" });
    let elapsed = format!("{:.2} {}", slot.elapsed(),
        system::term_str(lang, "seconds"));
    let short: String = slot.cmd.chars().take(80).collect();
    let short = if slot.cmd.chars().count() > 80 {
        format!("{short}…")
    } else {
        short
    };
    if slot.cfg.rich_mode && !*slot.rich_off.lock().unwrap() {
        let badge = |text: &str, style: Option<&str>| {
            let attr = style.map(|s| format!(" style=\"{s}\"")).unwrap_or_default();
            format!("<tg-button type=\"disabled\"{attr}>{}</tg-button>", esc(text))
        };
        let icon = if ok {
            tg("5332533929020761310", "☑️")
        } else {
            tg("5330273431898318607", "😖")
        };
        let head = [
            icon,
            badge("Terminal", Some("primary")),
            badge(word, Some(if ok { "success" } else { "danger" })),
            badge(&format!("exit {code}"),
                  Some(if ok { "success" } else { "danger" })),
        ].join(" ");
        let mut parts = vec![
            format!("<blockquote>{head}</blockquote>"),
            format!("<pre><code class=\"language-bash\">$ {}</code></pre>",
                esc(&short)),
            format!("<p>{} {}</p>", badge(&elapsed, None),
                badge(system::term_label(lang, "bg_started"), None)),
        ];
        // Jump link only in supergroups/channels (_msg_link).
        let target_id = match &*slot.target.lock().await {
            Some(TermTarget::Msg(msg)) => Some(msg.id()),
            Some(TermTarget::RichDirect { msg }) => Some(msg.id()),
            _ => None,
        };
        if slot.chat_id.to_string().starts_with("-100") {
            if let Some(mid) = target_id {
                let link = format!("https://t.me/c/{}/{mid}",
                    slot.chat_id.to_string()[4..].to_string());
                parts.push(format!(
                    "<tg-button-row><tg-button type=\"url\" style=\"primary\" url=\"{link}\">{}</tg-button></tg-button-row>",
                    esc(system::term_label(lang, "to_terminal"))));
            }
        }
        let mut session = inline::FormSession::rich(parts.join("\n"))
            .with_owner(st.ctx.owner_id())
            .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
            .with_ttl(3600);
        session.data = json!({"system": "terminal_notify"});
        let reply = target_id.map(|id| ReplySpec {
            msg_id: Some(id), ..Default::default()
        });
        if send_form(&st.client, st, slot.chat_id, session, reply,
                     false, true).await
        {
            return;
        }
    }
    let mark = if ok { "✅" } else { "❌" };
    let note = format!(
        "{mark} <b>{word}</b> · <code>{}</code> · exit {code} · {elapsed}",
        esc(&short));
    if let Ok(peer_ref) = resolve_peer_ref(
        &st.client, &st.ctx.session, &json!({"chat_id": slot.chat_id})).await
    {
        let _ = st.client.send_message(
            peer_ref, InputMessage::new().html(note)).await;
    }
}

async fn term_kill_group(pid: u32, slot: &TermSlot) {
    if pid == 0 {
        return;
    }
    let _ = tokio::process::Command::new("kill")
        .args(["-TERM", &format!("-{pid}")]).output().await;
    // SIGKILL only when still alive after 1 s (_kill_one).
    for _ in 0..10 {
        if *slot.done.lock().unwrap() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = tokio::process::Command::new("kill")
        .args(["-KILL", &format!("-{pid}")]).output().await;
}

/// Open the plain inline form (stdin/exit/next buttons) for a slot.
async fn term_open_plain_form(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    slot: &Arc<TermSlot>,
    lang: &str,
) -> bool {
    let Some(token) = st.cfg.lock().await.inline_bot_token.clone() else {
        return false;
    };
    if bot_username(st).await.is_none() {
        return false;
    }
    let mut session = inline::FormSession::new(term_render(slot, lang))
        .with_owner(st.ctx.owner_id())
        .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
        .with_ttl(3600)
        .with_keyboard(term_keyboard(slot, lang));
    session.data = json!({"system": "terminal", "chat_id": slot.chat_id,
                          "slot": slot.slot});
    let (sent, form_id) = send_form_id(
        client, st, slot.chat_id, session, None, false, true).await;
    if !sent {
        return false;
    }
    let rx = st.inline_shared.forms.wait_inline_id(&form_id);
    if let Ok(Ok(inline_id)) =
        tokio::time::timeout(Duration::from_secs(5), rx).await
    {
        *slot.target.lock().await =
            Some(TermTarget::Form { token, inline_id });
        if api_gate("DeleteMessages").is_ok() {
            let _ = msg.delete().await;
        }
        term_edit(st, slot, lang).await;
        return true;
    }
    false
}

/// Open the rich card form (stop button while running, none final).
async fn term_open_rich_form(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    slot: &Arc<TermSlot>,
    lang: &str,
) -> bool {
    if bot_username(st).await.is_none() {
        return false;
    }
    let mut session = inline::FormSession::rich(term_rich_render(slot, lang, true))
        .with_owner(st.ctx.owner_id())
        .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
        .with_ttl(3600)
        .with_keyboard(term_rich_keyboard(slot, lang));
    session.data = json!({"system": "terminal", "chat_id": slot.chat_id,
                          "slot": slot.slot});
    let (sent, form_id) = send_form_id(
        client, st, slot.chat_id, session, None, false, true).await;
    if !sent {
        return false;
    }
    let rx = st.inline_shared.forms.wait_inline_id(&form_id);
    if let Ok(Ok(inline_id)) =
        tokio::time::timeout(Duration::from_secs(5), rx).await
    {
        *slot.target.lock().await = Some(TermTarget::RichForm { inline_id });
        if api_gate("DeleteMessages").is_ok() {
            let _ = msg.delete().await;
        }
        term_edit(st, slot, lang).await;
        return true;
    }
    false
}

async fn terminal_cmd_main(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    _prefix: &str,
    lang: &str,
) {
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let cfg = system::term_cfg();
    let (slot_name, background, quiet, cmd) =
        parse_term_args(args, cfg.background);
    if cmd.trim().is_empty() {
        edit(msg, &format!("{} <i>{}</i>",
            tg("5465132703458270101", "🗯"),
            system::term_str(lang, "command_not_specified"))).await;
        return;
    }
    {
        let slots = st.term_slots.lock().await;
        if let Some(existing) = slots.get(&(chat_id, slot_name.clone())) {
            if !*existing.done.lock().unwrap() {
                let slot_label = if slot_name != "1" {
                    format!(" (@{})", esc(&slot_name))
                } else {
                    String::new()
                };
                let text = format!("{} <i>{}{slot_label}</i>",
                    tg("5465132703458270101", "🗯"),
                    system::term_str(lang, "command_already_running"));
                let _ = client.send_message(
                    cached_message_peer_ref(msg).await,
                    InputMessage::new().html(text)).await;
                return;
            }
        }
    }
    let slot = match term_spawn(st, chat_id, &slot_name, &cmd, quiet, background, lang).await {
        Ok(slot) => slot,
        Err(e) => {
            edit(msg, &format!("{} <i>{}</i> <code>{}</code>",
                tg("5465132703458270101", "🗯"),
                system::term_str(lang, "launch_error"),
                esc(&e))).await;
            return;
        }
    };
    if cfg.rich_mode && cfg.rich_direct && st.ctx.premium() {
        // Premium direct: own message becomes the card, no buttons,
        // no 1.5 s delay.
        *slot.target.lock().await =
            Some(TermTarget::RichDirect { msg: msg.clone() });
        term_edit(st, &slot, lang).await;
        return;
    }
    if cfg.rich_mode {
        // _delayed_rich: fast commands get a single final card.
        let client2 = client.clone();
        let msg2 = msg.clone();
        let st2 = Arc::clone(st);
        let slot2 = Arc::clone(&slot);
        let lang2 = lang.to_string();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            if slot2.target.lock().await.is_some() {
                return;
            }
            if !term_open_rich_form(&client2, &msg2, &st2, &slot2, &lang2).await {
                *slot2.rich_off.lock().unwrap() = true;
                if !term_open_plain_form(&client2, &msg2, &st2, &slot2, &lang2).await {
                    *slot2.target.lock().await =
                        Some(TermTarget::Msg(msg2.clone()));
                    term_edit(&st2, &slot2, &lang2).await;
                }
            }
        });
        return;
    }
    if term_open_plain_form(client, msg, st, &slot, lang).await {
        return;
    }
    *slot.target.lock().await = Some(TermTarget::Msg(msg.clone()));
    term_edit(st, &slot, lang).await;
}

fn parse_term_slot_arg(args: &str) -> (String, String) {
    system::parse_slot(args)
}

async fn tkill_cmd_main(msg: &Message, st: &Arc<State>, args: &str, lang: &str) {
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let rest = args.trim();
    let (slot_name, _) = if rest.is_empty() {
        ("1".to_string(), String::new())
    } else {
        parse_term_slot_arg(args)
    };
    let targets: Vec<Arc<TermSlot>> = {
        let slots = st.term_slots.lock().await;
        if slot_name == "all" {
            slots.iter()
                .filter(|((chat, _), s)| *chat == chat_id && !*s.done.lock().unwrap())
                .map(|(_, s)| Arc::clone(s)).collect()
        } else {
            slots.get(&(chat_id, slot_name.clone()))
                .filter(|s| !*s.done.lock().unwrap())
                .map(|s| vec![Arc::clone(s)]).unwrap_or_default()
        }
    };
    if targets.is_empty() {
        let done_exists = {
            let slots = st.term_slots.lock().await;
            slot_name != "all"
                && slots.get(&(chat_id, slot_name.clone()))
                    .map(|s| *s.done.lock().unwrap()).unwrap_or(false)
        };
        edit(msg, &format!("{} <i>{}</i>",
            if done_exists {
                tg("5465300082628763143", "💬")
            } else {
                tg("5465132703458270101", "🗯")
            },
            if done_exists {
                system::term_str(lang, "already_completed")
            } else {
                system::term_str(lang, "no_running_commands")
            },
        )).await;
        return;
    }
    let count = targets.len();
    for slot in targets {
        slot.kill.notify_waiters();
    }
    let suffix = if slot_name == "all" {
        format!(" ({count})")
    } else {
        String::new()
    };
    edit(msg, &format!("{} <i>{}{suffix}</i>",
        tg("5454096630372379732", "☑️"),
        system::term_str(lang, "command_stopped"))).await;
}

async fn ti_cmd_main(msg: &Message, st: &Arc<State>, args: &str, lang: &str) {
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    if args.trim().is_empty() {
        edit(msg, &format!("{} <i>{}</i>",
            tg("5465132703458270101", "🗯"),
            system::term_str(lang, "command_not_specified"))).await;
        return;
    }
    let (slot_name, text) = parse_term_slot_arg(args);
    let slot = {
        let slots = st.term_slots.lock().await;
        slots.get(&(chat_id, slot_name.clone())).map(Arc::clone)
    };
    let slot_part = if slot_name != "1" {
        format!(" <code>@{}</code>", esc(&slot_name))
    } else {
        String::new()
    };
    match slot {
        None => {
            edit(msg, &format!("{} <i>{}{slot_part}</i>",
                tg("5465132703458270101", "🗯"),
                system::term_str(lang, "no_running_commands"))).await;
        }
        Some(slot) if *slot.done.lock().unwrap() => {
            edit(msg, &format!("{} <i>{}{slot_part}</i>",
                tg("5465300082628763143", "💬"),
                system::term_str(lang, "already_completed"))).await;
        }
        Some(slot) => match slot.stdin_tx.send(text.clone()) {
            Ok(()) => {
                edit(msg, &format!("{} <i>stdin{slot_part} ← </i><code>{}</code>",
                    tg("5454096630372379732", "☑️"),
                    esc(&text))).await;
            }
            Err(_) => {
                edit(msg, &format!("{} <i>stdin{slot_part} closed (stdin_eof enabled?)</i>",
                    tg("5453943626921666997", "⚠️"))).await;
            }
        },
    }
}

async fn iterm_cmd_main(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    lang: &str,
) {
    match bot_username(st).await {
        None => {
            edit(msg, &format!("{} <i>{}</i>",
                tg("5465132703458270101", "🗯"),
                system::term_str(lang, "iterm_no_bot"))).await;
        }
        Some(bot) => {
            let text = format!("@{} t {}", bot.trim_start_matches('@'), args.trim());
            let sent = client.send_message(
                cached_message_peer_ref(msg).await,
                InputMessage::new().text(text.trim_end().to_string())).await;
            if sent.is_ok() && api_gate("DeleteMessages").is_ok() {
                let _ = msg.delete().await;
            }
        }
    }
}



// ---------------------------------------------------------------------- py
// evaluator.py .py in the python sidecar (pymodules::eval_py): locals
// client/c, kernel/k, me, r/r_text/r_html, m/event, bot, self, loader,
// utils, asyncio, telethon, Button, events, pipe_input/_, start_time;
// top-level await/return, last expression is the return value. The
// card design below is the original plain view.


// ------------------------------------------------------------- evaluator
// evaluator.py rendering: rich card (direct premium or inline form),
// plain card, result file. Designs live in system.rs.

async fn send_text_file(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    name: &str,
    content: &str,
    caption: &str,
    edit_in_place: bool,
) -> bool {
    let path = std::env::temp_dir().join(name);
    if std::fs::write(&path, content).is_err() {
        return false;
    }
    let ok = match client.upload_file(&path).await {
        Ok(uploaded) => {
            let input = InputMessage::new().html(caption.to_string())
                .document(uploaded);
            if edit_in_place {
                msg.edit(input).await.is_ok()
            } else {
                let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
                match resolve_peer_ref(client, &st.ctx.session,
                    &json!({"chat_id": chat_id})).await
                {
                    Ok(peer_ref) => {
                        client.send_message(peer_ref, input).await.is_ok()
                    }
                    Err(_) => false,
                }
            }
        }
        Err(_) => false,
    };
    let _ = std::fs::remove_file(&path);
    ok
}

/// Render an evaluator outcome: rich (direct/form, small-cap retry),
/// else plain card or file; rich_file rides as a separate document.
async fn render_eval_outcome(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    outcome: system::EvalOutcome,
) {
    let cfg = system::eval_cfg();
    if let Some((badges, no_badges)) = &outcome.rich {
        let mut done = false;
        if cfg.rich_direct && st.ctx.premium() {
            done = rich_edit_msg(st, msg, badges).await
                || rich_edit_msg(st, msg, no_badges).await;
            if !done {
                if let Some((b2, n2)) = &outcome.rich_small {
                    done = rich_edit_msg(st, msg, b2).await
                        || rich_edit_msg(st, msg, n2).await;
                }
            }
        } else if bot_username(st).await.is_some() {
            let mut session = inline::FormSession::rich(badges.clone())
                .with_owner(st.ctx.owner_id())
                .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
                .with_ttl(3600);
            session.data = json!({"system": "evaluator"});
            let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
            let (sent, form_id) = send_form_id(
                client, st, chat_id, session, None, false, true).await;
            if sent {
                let rx = st.inline_shared.forms.wait_inline_id(&form_id);
                if let Ok(Ok(inline_id)) =
                    tokio::time::timeout(Duration::from_secs(5), rx).await
                {
                    let empty = inline::InlineKeyboard::new();
                    done = rich_edit_inline(st, &inline_id, badges, &empty).await;
                    if !done {
                        if let Some((b2, _)) = &outcome.rich_small {
                            done = rich_edit_inline(st, &inline_id, b2, &empty).await;
                        }
                    }
                    if done && api_gate("DeleteMessages").is_ok() {
                        let _ = msg.delete().await;
                    }
                }
            }
        }
        if done {
            if let Some((name, content)) = &outcome.rich_file {
                send_text_file(client, msg, st, name, content, "", false).await;
            }
            return;
        }
    }
    if let Some((name, content, caption)) = &outcome.file {
        if send_text_file(client, msg, st, name, content, caption, true).await {
            return;
        }
    }
    edit(msg, &outcome.plain).await;
}

async fn evaluator_cmd_main(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    name: &str,
    args: &str,
    lang: &str,
) {
    let name = name.to_string();
    let args = args.to_string();
    let lang = lang.to_string();
    let outcome = tokio::task::spawn_blocking(move || {
        system::evaluator_full(&name, &args, &lang)
    }).await.unwrap_or_else(|_| system::EvalOutcome {
        plain: "❌".into(), rich: None, rich_small: None,
        file: None, rich_file: None,
    });
    render_eval_outcome(client, msg, st, outcome).await;
}

// ------------------------------------------------------------------ logs
// tester.py logs: level form, debug/all warning, filtered file.

fn logs_caption_main(level: &str, lang: &str, premium: bool) -> String {
    let (branch, sha) = git_branch_sha()
        .unwrap_or_else(|| ("main".into(), "unknown".into()));
    let url = format!("https://github.com/hairpin01/MCUB-fork/commit/{sha}");
    system::logs_caption(lang, level, VERSION, &branch, &sha, &url, premium)
}

async fn logs_send_file(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    level: &str,
    lang: &str,
) {
    let path = system::kernel_log_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        edit(msg, &format!("{} {}",
            tg("5433653135799228968", "📁"),
            system::tester_str(lang, "logs_not_found"))).await;
        return;
    };
    if text.trim().is_empty() {
        edit(msg, &format!("{} {}",
            tg("5359741159566484212", "🗳"),
            system::tester_str(lang, "logs_empty"))).await;
        return;
    }
    let Some(filtered) = system::filtered_log_text(&text, level) else {
        edit(msg, &format!("{} {}",
            tg("5359741159566484212", "🗳"),
            system::tester_str(lang, "logs_empty"))).await;
        return;
    };
    let caption = logs_caption_main(level, lang, st.ctx.premium());
    edit(msg, &format!("{} {}",
        tg("5893368370530621889", "🔜"),
        system::tester_str(lang, "logs_sending"))).await;
    if !send_text_file(client, msg, st, "kernel.log", &filtered,
                       &caption, true).await
    {
        edit(msg, &format!("<pre>{}</pre>", esc(&filtered))).await;
    }
}

async fn logs_cmd_main(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    lang: &str,
) {
    let arg = args.trim().to_lowercase();
    if arg.is_empty() {
        // Inline level form; plain text fallback without a bot.
        if bot_username(st).await.is_some() {
            let (text, rows) = system::logs_level_form(lang);
            let buttons = system_buttons(rows);
            let mut session = inline::FormSession::new(text)
                .with_owner(st.ctx.owner_id())
                .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
                .with_ttl(3600)
                .with_keyboard(py_keyboard(&buttons));
            session.data = json!({"system": "logs"});
            let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
            if send_form(client, st, chat_id, session, None, false, true).await {
                if api_gate("DeleteMessages").is_ok() {
                    let _ = msg.delete().await;
                }
                return;
            }
        }
        let out = system::handle_system("logs", args, ".", lang)
            .unwrap_or_default();
        edit(msg, &out).await;
        return;
    }
    if ["debug", "all"].contains(&arg.as_str()) {
        if bot_username(st).await.is_some() {
            let (text, rows) = system::logs_warning_form(lang, &arg);
            let buttons = system_buttons(rows);
            let mut session = inline::FormSession::new(text)
                .with_owner(st.ctx.owner_id())
                .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
                .with_ttl(3600)
                .with_keyboard(py_keyboard(&buttons));
            session.data = json!({"system": "logs"});
            let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
            if send_form(client, st, chat_id, session, None, false, true).await {
                if api_gate("DeleteMessages").is_ok() {
                    let _ = msg.delete().await;
                }
                return;
            }
        }
    }
    if ["info", "warning", "error", "critical", "debug", "all"]
        .contains(&arg.as_str())
    {
        logs_send_file(client, msg, st, &arg, lang).await;
        return;
    }
    // clear / tail / invalid: exact system texts.
    let out = system::handle_system("logs", args, ".", lang)
        .unwrap_or_default();
    edit(msg, &out).await;
}

async fn logs_callback(
    bot: &inline::BotApiClient,
    st: &Arc<State>,
    cb: &inline::CallbackEvent,
    lang: &str,
) {
    let target = match (&cb.inline_message_id, cb.chat_id, cb.message_id) {
        (Some(id), _, _) => Some(inline::EditTarget::InlineMessage(id.clone())),
        (None, Some(chat_id), Some(message_id)) => {
            Some(inline::EditTarget::ChatMessage { chat_id, message_id })
        }
        _ => None,
    };
    let edit = |text: String, kb: inline::InlineKeyboard| {
        let bot = bot.clone();
        let target = target.clone();
        async move {
            if let Some(target) = &target {
                let _ = bot.edit_message_text(
                    target, &text, Some("HTML"), Some(&kb)).await;
            }
        }
    };
    let data = cb.data.as_str();
    if data == "logs_cancel" {
        edit(format!("{} {}",
            tg("5229113891081956317", "➖"),
            system::tester_str(lang, "logs_cancelled")),
            inline::InlineKeyboard::new()).await;
    } else if data == "logs_back" {
        let (text, rows) = system::logs_level_form(lang);
        edit(text, py_keyboard(&system_buttons(rows))).await;
    } else if let Some(level) = data.strip_prefix("logs_level_") {
        if ["debug", "all"].contains(&level) {
            let (text, rows) = system::logs_warning_form(lang, level);
            edit(text, py_keyboard(&system_buttons(rows))).await;
        } else {
            logs_callback_send(bot, st, cb, level, lang).await;
        }
    } else if let Some(level) = data.strip_prefix("logs_confirm_") {
        logs_callback_send(bot, st, cb, level, lang).await;
    }
    let _ = bot.answer_callback_query(&cb.id, None, false).await;
}

async fn logs_callback_send(
    bot: &inline::BotApiClient,
    st: &Arc<State>,
    cb: &inline::CallbackEvent,
    level: &str,
    lang: &str,
) {
    let target = match (&cb.inline_message_id, cb.chat_id, cb.message_id) {
        (Some(id), _, _) => Some(inline::EditTarget::InlineMessage(id.clone())),
        (None, Some(chat_id), Some(message_id)) => {
            Some(inline::EditTarget::ChatMessage { chat_id, message_id })
        }
        _ => None,
    };
    let Some(target) = target else { return };
    let path = system::kernel_log_path();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    if text.trim().is_empty() {
        let _ = bot.edit_message_text(&target,
            &format!("{} {}", tg("5359741159566484212", "🗳"),
                system::tester_str(lang, "logs_empty")),
            Some("HTML"), None).await;
        return;
    }
    let Some(filtered) = system::filtered_log_text(&text, level) else {
        let _ = bot.edit_message_text(&target,
            &format!("{} {}", tg("5359741159566484212", "🗳"),
                system::tester_str(lang, "logs_empty")),
            Some("HTML"), None).await;
        return;
    };
    let _ = bot.edit_message_text(&target,
        &format!("{} {}", tg("5893368370530621889", "🔜"),
            system::tester_str(lang, "logs_sending")),
        Some("HTML"), None).await;
    let caption = logs_caption_main(level, lang, st.ctx.premium());
    let file_path = std::env::temp_dir().join("kernel.log");
    if std::fs::write(&file_path, &filtered).is_ok() {
        if let Ok(uploaded) = st.client.upload_file(&file_path).await {
            let chat_id = cb.chat_id.unwrap_or(0);
            if let Ok(peer_ref) = resolve_peer_ref(
                &st.client, &st.ctx.session,
                &json!({"chat_id": chat_id})).await
            {
                let input = InputMessage::new().html(caption)
                    .document(uploaded);
                let _ = st.client.send_message(peer_ref, input).await;
            }
        }
        let _ = std::fs::remove_file(&file_path);
    }
}

// ---------------------------------------------------------------- teaser
// tester.py teaser: recording edit, run the command capturing its
// output, report file with the original sections.

async fn teaser_cmd_main(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    prefix: &str,
    lang: &str,
) {
    let cmd_line = args.trim().to_string();
    if cmd_line.is_empty() {
        edit(msg, &format!("{} {}",
            tg("5465132703458270101", "🗯"),
            system::tester_str(lang, "teaser_no_cmd"))).await;
        return;
    }
    let body = cmd_line.trim_start_matches(prefix);
    let mut parts = body.splitn(2, char::is_whitespace);
    let name = parts.next().unwrap_or("").to_lowercase();
    let cmd_args = parts.next().unwrap_or("").trim().to_string();
    let known = system::SYSTEM_COMMANDS.contains(&name.as_str())
        || BUILTIN_COMMANDS.contains(&name.as_str())
        || COMMANDS.iter().any(|c| c.name == name)
        || st.py.as_ref()
            .map(|py| py.commands().iter().any(|c| c == &name))
            .unwrap_or(false);
    if !known {
        edit(msg, &format!("{} {} <code>{}</code>",
            tg("5465132703458270101", "🗯"),
            system::tester_str(lang, "teaser_not_found"),
            esc(&name))).await;
        return;
    }
    edit(msg, &format!("{} {} <code>{}</code>...",
        tg("5433982607035474385", "🎥"),
        system::tester_str(lang, "teaser_recording"),
        esc(&cmd_line))).await;
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let sender_id = msg.sender_id().and_then(|p| p.bare_id()).unwrap_or(0);
    let t0 = Instant::now();
    let mut event_calls: Vec<String> = Vec::new();
    let output = if let Some(out) =
        system::handle_system(&name, &cmd_args, prefix, lang)
    {
        event_calls.push(format!("edit(text={out:?})"));
        out
    } else if let Some(py) = &st.py {
        let outputs = py.dispatch_full_extra(
            &name, &cmd_args, &cmd_line, chat_id, sender_id,
            msg.id() as i64, message_json(msg)).await
            .unwrap_or_default();
        for o in &outputs {
            event_calls.push(format!("{}: {}", o.kind, o.html));
        }
        outputs.iter().map(|o| o.html.clone())
            .collect::<Vec<_>>().join("\n")
    } else {
        String::new()
    };
    let elapsed = t0.elapsed().as_secs_f64();
    let kernel_log = std::fs::read_to_string(system::kernel_log_path())
        .map(|t| t.lines().rev().take(50).collect::<Vec<_>>()
            .into_iter().rev().collect::<Vec<_>>().join("\n"))
        .unwrap_or_default();
    let report = format!(
        "[system]\nversion: {VERSION}\nplatform: {}\n\n[command]\n{cmd_line}\n\n[event]\nchat_id: {chat_id}\nsender_id: {sender_id}\nmessage_id: {}\n\n[permissions]\nowner\n\n[db_cache]\n-\n\n[timing]\n{elapsed:.3}s\n\n[event_calls]\n{}\n\n[kernel_log]\n{kernel_log}\n\n[output]\n{output}\n",
        platform(),
        msg.id(),
        event_calls.join("\n"),
    );
    let caption = format!("✅ {} <code>{}</code> {}",
        system::tester_str(lang, "teaser_done"),
        esc(&cmd_line),
        system::tester_str(lang, "teaser_recorded"));
    if !send_text_file(client, msg, st, "teaser.txt", &report,
                       &caption, true).await
    {
        edit(msg, &caption).await;
    }
}

// -------------------------------------------------------------- settings
// settings.py paths that need the message: reply target/file.

async fn setprefix_cmd_main(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    prefix: &str,
    lang: &str,
) {
    // Original target resolution: explicit id/@username/reply, else
    // reply author, else the sender (owner). system.rs alone does
    // not know the owner id (config may not carry it), which made
    // plain `.setprefix !` fail with "Owner target is invalid".
    let words: Vec<&str> = args.split_whitespace().collect();
    if words.len() == 1 || (words.len() == 2
        && words[1].eq_ignore_ascii_case("reply")) {
        let mut target = st.owner_id();
        if msg.reply_to_message_id().is_some() {
            // A reply target that cannot be resolved must not fall
            // back to the owner: that silently turned a sudo's
            // personal "w" into the global prefix (banner Prefix: w).
            match msg.get_reply().await {
                Ok(Some(reply)) => {
                    match reply.sender_id().and_then(|p| p.bare_id()) {
                        Some(sender) => target = sender,
                        None => {
                            edit(msg, "❌ <b>Owner target is invalid</b>").await;
                            return;
                        }
                    }
                }
                _ => {
                    edit(msg, "❌ <b>Owner target is invalid</b>").await;
                    return;
                }
            }
        }
        if target > 0 {
            let out = system::handle_system(
                "setprefix", &format!("{} {target}", words[0]),
                prefix, lang).unwrap_or_default();
            edit(msg, &out).await;
            return;
        }
    }
    if words.len() == 2 && words[1].starts_with('@') {
        // Invalid username format never reaches resolveUsername.
        if let Some(username) = loader::valid_username(words[1]) {
            if let Ok(Some(peer)) = client.resolve_username(&username).await {
            if let Some(id) = peer.id().bare_id() {
                let out = system::handle_system(
                    "setprefix", &format!("{} {id}", words[0]),
                    prefix, lang).unwrap_or_default();
                edit(msg, &out).await;
                return;
            }
            }
        }
    }
    let out = system::handle_system("setprefix", args, prefix, lang)
        .unwrap_or_default();
    edit(msg, &out).await;
}

async fn addalias_cmd_main(
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    prefix: &str,
    lang: &str,
) {
    // system.rs cannot see py module commands; accept those here with
    // the original created text.
    if let Some((alias, command)) = args.split_once('=') {
        let alias = alias.trim().to_string();
        let command = command.trim().to_string();
        let base = command.split_whitespace().next().unwrap_or("").to_string();
        let py_known = st.py.as_ref()
            .map(|py| py.commands().iter().any(|c| c == &base))
            .unwrap_or(false);
        let system_known = system::SYSTEM_COMMANDS.contains(&base.as_str())
            || BUILTIN_COMMANDS.contains(&base.as_str());
        if py_known && !system_known && !alias.is_empty() {
            let mut root = read_config_value();
            if let Some(obj) = root.as_object_mut() {
                let aliases = obj.entry("aliases")
                    .or_insert_with(|| json!({}));
                if let Some(map) = aliases.as_object_mut() {
                    map.insert(alias.clone(), json!(command));
                }
            }
            let _ = std::fs::write("config.json",
                serde_json::to_string_pretty(&root).unwrap_or_default());
            edit(msg, &format!("{} <code>{}{}</code> → <code>{}{}</code>",
                tg("5902002809573740949", "✅"),
                prefix, esc(&alias), prefix, esc(&command))).await;
            return;
        }
    }
    let out = system::handle_system("addalias", args, prefix, lang)
        .unwrap_or_default();
    edit(msg, &out).await;
}

async fn iloadalias_cmd_main(
    client: &Client,
    msg: &Message,
    _st: &Arc<State>,
    args: &str,
    lang: &str,
) {
    // Reply file/text first (settings.py), else URL/raw JSON in system.
    if let Ok(Some(reply)) = msg.get_reply().await {
        let dest = std::env::temp_dir().join("rcub_aliases_import.json");
        if download_message_media_resilient(client, &reply, &dest)
            .await.is_ok_and(|downloaded| downloaded) {
            if let Ok(text) = std::fs::read_to_string(&dest) {
                let out = system::import_aliases_json(&text, lang);
                let _ = std::fs::remove_file(&dest);
                edit(msg, &out).await;
                return;
            }
        }
        let text = reply.text().trim().to_string();
        if !text.is_empty() {
            let out = system::import_aliases_json(&text, lang);
            edit(msg, &out).await;
            return;
        }
    }
    let out = system::handle_system("iloadalias", args, ".", lang)
        .unwrap_or_default();
    edit(msg, &out).await;
}

async fn unla_cmd_main(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    prefix: &str,
    lang: &str,
) {
    let Some(json_text) = system::aliases_export_json() else {
        let out = system::handle_system("unla", "", prefix, lang)
            .unwrap_or_default();
        edit(msg, &out).await;
        return;
    };
    edit(msg, &format!("📤 {}",
        system::settings_str(lang, "exporting_aliases"))).await;
    let caption = format!(
        "📄 {}: aliases.json\n\n<blockquote><code>{prefix}iloadalias</code> {}</blockquote>",
        system::settings_str(lang, "aliases_word"),
        system::settings_str(lang, "for_import"));
    if !send_text_file(client, msg, st, "aliases.json", &json_text,
                       &caption, true).await
    {
        edit(msg, &format!("{caption}\n<pre>{}</pre>", esc(&json_text))).await;
    }
}

async fn py_cmd_main(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    _prefix: &str,
    lang: &str,
) {
    let ru = lang == "ru";
    // evaluator.py: html.unescape + NBSP, usage when empty.
    let code = system::html_unescape(args.trim()).replace('\u{a0}', " ");
    if code.is_empty() {
        let out = system::evaluator_full("py", "", lang).plain;
        edit(msg, &out).await;
        return;
    }
    let Some(py) = &st.py else {
        // Sidecar off: plain python3 fallback, same card shape.
        let out = run_shell(&format!("python3 -c {}", shell_quote(&code))).await;
        edit(msg, &py_card(&code, &out, "", false, 0.0, lang)).await;
        return;
    };
    let mut extra = message_json(msg);
    if let Ok(Some(reply)) = msg.get_reply().await {
        extra["reply"] = message_json(&reply);
    }
    let t0 = Instant::now();
    let outputs = py.eval_py(&code, extra).await;
    let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
    let mut eval_out = None;
    let mut others = Vec::new();
    for output in outputs {
        if output.kind == "eval" {
            eval_out = Some(output);
        } else {
            others.push(output);
        }
    }
    if !others.is_empty() {
        render_py_outputs(client, msg, st, others).await;
    }
    let Some(eval_out) = eval_out else {
        edit(msg, &format!("{} <b>{}</b>",
            tg("5388785832956016892", "❌"),
            if ru { "Ошибка: sidecar не ответил" } else { "Error: sidecar did not answer" }))
            .await;
        return;
    };
    let ex = &eval_out.extra;
    let stdout = ex.get("stdout").and_then(Json::as_str).unwrap_or("").to_string();
    let result = ex.get("result").and_then(Json::as_str).unwrap_or("").to_string();
    let has_return = ex.get("has_return").and_then(Json::as_bool).unwrap_or(false);
    let error = ex.get("error").and_then(Json::as_str).map(str::to_string)
        .or_else(|| ex.get("traceback").and_then(Json::as_str).map(str::to_string));
    let elapsed = ex.get("elapsed_ms").and_then(Json::as_f64).unwrap_or(elapsed);
    let card = match &error {
        Some(tb) => py_error_card(&code, tb, elapsed, lang),
        None => py_card(&code, &stdout, &result, has_return, elapsed, lang),
    };
    // Rich card when enabled (evaluator.py _rich_card sections).
    let cfg = system::eval_cfg();
    if cfg.rich_mode {
        let sections: Vec<(&str, &str)> = vec![
            ("output", stdout.as_str()),
            ("error", error.as_deref().unwrap_or("")),
            ("return", if has_return && error.is_none() {
                result.as_str()
            } else {
                ""
            }),
        ];
        let caps = system::eval_caps(&cfg);
        let biggest = [code.chars().count(), stdout.chars().count(),
            result.chars().count(),
            error.as_deref().map(|e| e.chars().count()).unwrap_or(0)]
            .into_iter().max().unwrap_or(0);
        let make = |cap: usize| {
            let note = biggest > cap && cfg.output_file;
            (
                system::eval_rich_render("Python", "py", &code, &sections,
                    error.is_none(), elapsed, true, cap, note, lang, &cfg),
                system::eval_rich_render("Python", "py", &code, &sections,
                    error.is_none(), elapsed, false, cap, note, lang, &cfg),
            )
        };
        let outcome = system::EvalOutcome {
            plain: card.clone(),
            rich: Some(make(caps[0])),
            rich_small: if caps.len() > 1 && biggest > caps[1] {
                Some(make(caps[1]))
            } else {
                None
            },
            file: None,
            rich_file: if cfg.output_file && biggest > caps[0] {
                let mut body = format!("# code\n{code}");
                if !stdout.trim().is_empty() {
                    body += &format!("\n\n# output\n{stdout}");
                }
                if let Some(tb) = &error {
                    body += &format!("\n\n# error\n{tb}");
                } else if has_return {
                    body += &format!("\n\n# return\n{result}");
                }
                Some((format!("eval_{}.txt",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs()).unwrap_or(0)), body))
            } else {
                None
            },
        };
        render_eval_outcome(client, msg, st, outcome).await;
        return;
    }
    if card.chars().count() > 4600 {
        // Original: result as eval_result.txt document in the same edit.
        let content = error.clone().unwrap_or_else(|| {
            format!("{stdout}\n{result}")
        });
        let path = std::env::temp_dir().join("eval_result.txt");
        let _ = std::fs::write(&path, &content);
        let caption = format!(
            "{} <b>{}</b>\n<blockquote expandable><code>{}</code></blockquote>\n{} <b>{}</b>\n<blockquote>{} <i>{}</i> <code>{}</code></blockquote>",
            tg("5300928913956938544", "💻"),
            system::eval_str(lang, "code"),
            esc(&code.chars().take(1000).collect::<String>()),
            tg("5368513458469878442", "🧬"),
            system::eval_str(lang, "result_file"),
            tg("5404366668635865453", "💠"),
            system::eval_str(lang, "executed_in"),
            system::eval_elapsed(elapsed, lang),
        );
        match client.upload_file(&path).await {
            Ok(uploaded) => {
                let input = InputMessage::new().html(caption).document(uploaded);
                if msg.edit(input).await.is_err() {
                    edit(msg, &card).await;
                }
            }
            Err(_) => {
                edit(msg, &card).await;
            }
        }
        let _ = std::fs::remove_file(&path);
        return;
    }
    edit(msg, &card).await;
}

/// One plain-card section body: an HTML result (r.html_text)
/// renders formatted through the whitelist sanitizer, anything
/// else stays escaped inside <code> exactly as before.
fn eval_section_body(raw: &str) -> String {
    match system::eval_html_fragment(raw, false) {
        Some(fragment) if fragment.contains("<blockquote") => fragment,
        Some(fragment) => format!("<blockquote expandable>{fragment}</blockquote>"),
        None => format!("<blockquote expandable><code>{}</code></blockquote>",
            esc(raw)),
    }
}

fn py_card(code: &str, stdout: &str, result: &str, has_return: bool,
           elapsed: f64, lang: &str) -> String {
    let dna = tg("5368513458469878442", "🧬");
    let mut sections = Vec::new();
    let stdout = stdout.trim_end_matches('\n');
    if !stdout.is_empty() {
        sections.push(format!(
            "{dna} <b>{}</b>\n{}",
            system::eval_str(lang, "result_header_stdout"),
            eval_section_body(stdout)));
    }
    if has_return {
        sections.push(format!(
            "{dna} <b>{}</b>\n{}",
            system::eval_str(lang, "result_header_return"),
            eval_section_body(result)));
    }
    let code_shown = if code.chars().count() > 1000 {
        format!("{}...", code.chars().take(1000).collect::<String>())
    } else {
        code.to_string()
    };
    format!(
        "{} <b>{}</b>\n<blockquote expandable><code>{}</code></blockquote>\n{}\n<blockquote>{} <i>{}</i> <code>{}</code></blockquote>",
        tg("5300928913956938544", "💻"),
        system::eval_str(lang, "code"),
        esc(&code_shown),
        sections.join("\n"),
        tg("5404366668635865453", "💠"),
        system::eval_str(lang, "executed_in"),
        system::eval_elapsed(elapsed, lang),
    )
}

fn py_error_card(code: &str, traceback: &str, elapsed: f64, lang: &str) -> String {
    let clean = traceback.replace("Traceback (most recent call last):\n", "");
    let lines: Vec<&str> = clean.lines().filter(|l| !l.is_empty()).collect();
    let (stack, error) = if lines.len() > 1 {
        (lines[..lines.len() - 1].join("\n"), lines[lines.len() - 1].to_string())
    } else {
        (String::new(), lines.first().copied().unwrap_or("Unknown error").to_string())
    };
    let mut result = String::new();
    if !stack.is_empty() {
        result += &format!("<code>{}</code>\n", esc(&stack));
    }
    result += &format!("{} <code>{}</code>",
        tg("5388785832956016892", "❌"), esc(&error));
    let code_shown = if code.chars().count() > 1000 {
        format!("{}...", code.chars().take(1000).collect::<String>())
    } else {
        code.to_string()
    };
    format!(
        "{} <b>{}</b>\n<blockquote expandable><code>{}</code></blockquote>\n{} <b>{}</b>\n<blockquote expandable>{result}</blockquote>\n<blockquote>{} <i>{}</i> <code>{}</code></blockquote>",
        tg("5300928913956938544", "💻"),
        system::eval_str(lang, "code"),
        esc(&code_shown),
        tg("5368513458469878442", "🧬"),
        system::eval_str(lang, "result_header_error"),
        tg("5404366668635865453", "💠"),
        system::eval_str(lang, "executed_in"),
        system::eval_elapsed(elapsed, lang),
    )
}

// ---------------------------------------------------------- set_inline_bot
// switch_inline.py: validate, creating edit, real BotFather/MTProto
// provision (inline::provision_bot), persist token+username, applied.

async fn set_inline_bot_cmd(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    prefix: &str,
    lang: &str,
) {
    let ru = lang == "ru";
    let raw = args.trim();
    let username = raw.strip_prefix('@').unwrap_or(raw).to_string();
    let valid = (5..=32).contains(&username.len())
        && username.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && username.to_lowercase().ends_with("bot");
    if !valid {
        edit(msg, &format!(
            "{} {}: <code>{prefix}set_inline_bot @username_bot</code> <i>{}</i>",
            tg("5260426225599405269", "🪄"),
            if ru { "Укажи юзернейм бота" } else { "Specify bot username" },
            if ru { "bot в конце обязателен!" } else { "username must end with bot!" },
        )).await;
        return;
    }
    edit(msg, &format!("{} {} <code>@{}</code>...",
        tg("5375407018418904583", "🪩"),
        if ru { "Создаю" } else { "Creating" },
        esc(&username))).await;
    let opts = inline::ProvisionOptions {
        username: Some(username.clone()),
        configure: true,
        ..Default::default()
    };
    let res = inline::provision_bot(Some(client), opts).await;
    if res.success {
        {
            let mut c = st.cfg.lock().await;
            if res.token.is_some() {
                c.inline_bot_token = res.token.clone();
            }
            c.inline_bot_username = res.username.clone()
                .or_else(|| Some(username.clone()));
            save_config(&c);
        }
        *st.ctx.bot_username.lock().await = res.username.clone()
            .or_else(|| Some(username.clone()));
        st.inline_shared.set_bot_username(
            res.username.clone().or_else(|| Some(username)));
        edit(msg, &format!("{} <b>{}</b> <i>{}</i>",
            tg("5435933711893797296", "🎉"),
            if ru { "Инлайн-бот применён." } else { "Inline bot applied." },
            if ru { "Перезапусти юзербот" } else { "Restart the userbot" })).await;
    } else {
        let error = res.error.clone().unwrap_or_else(|| res.message.clone());
        edit(msg, &format!("{} {}: <code>{}</code>",
            tg("5370843963559254781", "❌"),
            if ru { "Не удалось создать inline-бота" }
            else { "Failed to create inline bot" },
            esc(if error.is_empty() { "unknown error" } else { &error }))).await;
    }
}

// --------------------------------------------------------------- log_setup
// log_bot.py setup_log_chat: existing id -> ensure bot access; else
// find MCUB-logs dialog; else CreateChat + ExportChatInvite (link to
// console log) + invite bot + promote (EditChatAdmin / channels
// EditAdmin rank "MCUB logs").

fn log_chat_bare(bot_api_id: i64) -> (i64, bool) {
    // (bare id, is_channel)
    if bot_api_id <= -1_000_000_000_000 {
        (-bot_api_id - 1_000_000_000_000, true)
    } else {
        (-bot_api_id, false)
    }
}

async fn log_ensure_bot_access(
    client: &Client,
    st: &Arc<State>,
    log_chat_id: i64,
) -> Result<(), String> {
    use grammers_tl_types::functions as f;
    let Some(bot_name) = bot_username(st).await else {
        return Ok(()); // no bot configured: chat alone still counts
    };
    let bot_ref = resolve_peer_ref(client, &st.ctx.session,
        &json!({"username": bot_name.trim_start_matches('@')})).await?;
    let bot_user: grammers_tl_types::enums::InputUser = bot_ref.into();
    let (bare, is_channel) = log_chat_bare(log_chat_id);
    if is_channel {
        let peer_ref = resolve_peer_ref(client, &st.ctx.session,
            &json!({"chat_id": log_chat_id})).await?;
        let channel: grammers_tl_types::enums::InputChannel = peer_ref.into();
        if api_gate("InviteToChannel").is_ok() {
            let _ = client.invoke(&f::channels::InviteToChannel {
                channel: channel.clone(),
                users: vec![bot_user.clone()],
            }).await;
        }
        if api_gate("EditAdmin").is_ok() {
            client.invoke(&f::channels::EditAdmin {
                channel,
                user_id: bot_user,
                admin_rights: grammers_tl_types::enums::ChatAdminRights::Rights(
                    grammers_tl_types::types::ChatAdminRights {
                        change_info: true,
                        post_messages: true,
                        edit_messages: true,
                        delete_messages: true,
                        ban_users: true,
                        invite_users: true,
                        pin_messages: true,
                        add_admins: false,
                        anonymous: false,
                        manage_call: false,
                        other: true,
                        manage_topics: false,
                        post_stories: false,
                        edit_stories: false,
                        delete_stories: false,
                        manage_direct_messages: false,
                        manage_linked_peers: false,
                        manage_ranks: false,
                        manage_welcome_messages: false,
                    }),
                rank: Some("MCUB logs".into()),
            }).await.map_err(|e| e.to_string())?;
        }
    } else {
        if api_gate("AddChatUser").is_ok() {
            let _ = client.invoke(&f::messages::AddChatUser {
                chat_id: bare,
                user_id: bot_user.clone(),
                fwd_limit: 0,
            }).await;
        }
        if api_gate("EditChatAdmin").is_ok() {
            client.invoke(&f::messages::EditChatAdmin {
                chat_id: bare,
                user_id: bot_user,
                is_admin: true,
            }).await.map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

async fn log_setup_cmd(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    prefix: &str,
    lang: &str,
) {
    use grammers_tl_types::functions as f;
    let ru = lang == "ru";
    // Explicit id: save it (system.rs text path) + ensure access.
    if let Ok(id) = args.trim().parse::<i64>() {
        if id != 0 {
            if let Some(out) = system::handle_system("log_setup", args, prefix, lang) {
                let _ = log_ensure_bot_access(client, st, id).await;
                edit(msg, &out).await;
                return;
            }
        }
    }
    edit(msg, if ru {
        "Настраиваю лог-группу..."
    } else {
        "Setting up log group..."
    }).await;
    let result: Result<i64, String> = async {
        let existing = {
            let c = st.cfg.lock().await;
            c.extra.get("log_chat_id").and_then(Json::as_i64)
                .filter(|id| *id != 0)
                .or(c.developer_chat_id)
        };
        if let Some(id) = existing {
            let _ = log_ensure_bot_access(client, st, id).await;
            return Ok(id);
        }
        // Search dialogs for an existing MCUB-logs chat.
        if api_gate("GetDialogs").is_ok() {
            if let Ok(dialogs) = client.invoke(&f::messages::GetDialogs {
                exclude_pinned: false,
                folder_id: None,
                offset_date: 0,
                offset_id: 0,
                offset_peer: grammers_tl_types::enums::InputPeer::Empty,
                limit: 100,
                hash: 0,
            }).await {
                let chats = match dialogs {
                    grammers_tl_types::enums::messages::Dialogs::Dialogs(d) => d.chats,
                    grammers_tl_types::enums::messages::Dialogs::Slice(d) => d.chats,
                    grammers_tl_types::enums::messages::Dialogs::NotModified(_) => vec![],
                };
                for chat in chats {
                    let (title, bot_api) = match &chat {
                        grammers_tl_types::enums::Chat::Chat(t) =>
                            (t.title.clone(), -t.id),
                        grammers_tl_types::enums::Chat::Channel(t) =>
                            (t.title.clone(), -1_000_000_000_000 - t.id),
                        _ => continue,
                    };
                    if title.contains("MCUB-logs") {
                        let _ = log_ensure_bot_access(client, st, bot_api).await;
                        return Ok(bot_api);
                    }
                }
            }
        }
        // Create the chat with self + inline bot.
        let me = client.get_me().await.map_err(|e| e.to_string())?;
        let first_name = me.first_name().unwrap_or_default().to_string();
        let mut users = vec![grammers_tl_types::enums::InputUser::UserSelf];
        if let Some(bot_name) = bot_username(st).await {
            if let Ok(bot_ref) = resolve_peer_ref(client, &st.ctx.session,
                &json!({"username": bot_name.trim_start_matches('@')})).await
            {
                users.push(bot_ref.into());
            }
        }
        api_gate("CreateChat")?;
        let created = client.invoke(&f::messages::CreateChat {
            users,
            title: format!("MCUB-logs [{first_name}]"),
            ttl_period: None,
        }).await.map_err(|e| e.to_string())?;
        let grammers_tl_types::enums::messages::InvitedUsers::Users(created) =
            created;
        let chats = match created.updates {
            grammers_tl_types::enums::Updates::Updates(u) => u.chats,
            grammers_tl_types::enums::Updates::Combined(u) => u.chats,
            _ => vec![],
        };
        let mut log_chat_id = None;
        for chat in chats {
            match chat {
                grammers_tl_types::enums::Chat::Chat(t)
                    if t.title.contains("MCUB-logs") =>
                {
                    log_chat_id = Some(-t.id);
                }
                grammers_tl_types::enums::Chat::Channel(t)
                    if t.title.contains("MCUB-logs") =>
                {
                    log_chat_id = Some(-1_000_000_000_000 - t.id);
                }
                _ => {}
            }
        }
        let log_chat_id = log_chat_id
            .ok_or_else(|| "created chat id not found in updates".to_string())?;
        // Invite link: console log only, like the original.
        if let Ok(peer_ref) = resolve_peer_ref(client, &st.ctx.session,
            &json!({"chat_id": log_chat_id})).await
        {
            let peer: grammers_tl_types::enums::InputPeer = peer_ref.into();
            if api_gate("ExportChatInvite").is_ok() {
                if let Ok(invite) = client.invoke(&f::messages::ExportChatInvite {
                    legacy_revoke_permanent: false,
                    request_needed: false,
                    peer,
                    expire_date: None,
                    usage_limit: None,
                    title: None,
                    subscription_pricing: None,
                }).await {
                    if let grammers_tl_types::enums::ExportedChatInvite::ChatInviteExported(invite) = invite {
                        let _ = &invite.link;
                    }
                }
            }
        }
        log_ensure_bot_access(client, st, log_chat_id).await?;
        Ok(log_chat_id)
    }.await;
    match result {
        Ok(id) => {
            {
                let mut c = st.cfg.lock().await;
                c.extra.insert("log_chat_id".into(), json!(id));
                c.developer_chat_id = Some(id);
                save_config(&c);
            }
            edit(msg, &format!("✅ {}\nID: `{id}`",
                if ru { "Лог-группа настроена" } else { "Log group configured" })).await;
        }
        Err(e) => {
            eprintln!(" [log_bot] setup failed: {e}");
            edit(msg, if ru {
                "❌ Не удалось настроить"
            } else {
                "❌ Failed to configure"
            }).await;
        }
    }
}

// --------------------------------------------------------------------- dlm
// loader.py catalog + repo choice form + install by name/-send/-list.
// Default repo first, then config repositories (addrepo list).

const DLM_DEFAULT_REPO: &str =
    "https://raw.githubusercontent.com/hairpin01/repo-MCUB-fork/main";

struct DlmPending {
    /// "search" | "choice"
    kind: String,
    query: String,
    /// (repo URL, module name) results / choices: URL, not index,
    /// so addrepo/delrepo between form and click cannot retarget.
    results: Vec<(String, String)>,
    send_only: bool,
    chat_id: i64,
    created: Instant,
}
async fn dlm_pending_insert(st: &Arc<State>, id: String, pending: DlmPending) {
    let mut map = st.dlm_pending.lock().await;
    map.retain(|_, p| p.created.elapsed() < Duration::from_secs(300));
    while map.len() >= 128 {
        if let Some(oldest) = map.iter()
            .min_by_key(|(_, p)| p.created)
            .map(|(k, _)| k.clone())
        {
            map.remove(&oldest);
        } else {
            break;
        }
    }
    map.insert(id, pending);
}
async fn dlm_pending_take(st: &Arc<State>, id: &str) -> Option<DlmPending> {
    let mut map = st.dlm_pending.lock().await;
    map.retain(|_, p| p.created.elapsed() < Duration::from_secs(300));
    map.remove(id)
}

/// Default repo first, then config repositories. Config values are
/// validated/normalized on load (repository.py load()): invalid or
/// private-literal repos from a hand-edited/imported config are
/// dropped, duplicates (incl. default) merged.
fn dlm_repos(st: &State) -> Vec<String> {
    let mut repos = vec![DLM_DEFAULT_REPO.to_string()];
    if let Ok(c) = load_config() {
        for repo in c.repositories {
            if let Ok(normalized) = loader::normalize_repo_url(&repo) {
                if !repos.contains(&normalized) {
                    repos.push(normalized);
                }
            }
        }
    }
    let _ = st;
    repos
}


/// Strip exactly one trailing .py (case-insensitive).
fn strip_py_suffix(name: &str) -> String {
    let name = name.trim();
    if name.len() > 3 && name[name.len() - 3..].eq_ignore_ascii_case(".py") {
        name[..name.len() - 3].to_string()
    } else {
        name.to_string()
    }
}

fn parse_repo_list(text: &str) -> Vec<String> {
    loader::parse_repo_list(text)
}

async fn dlm_fetch(url: &str) -> Option<String> {
    loader::fetch_text(url, loader::MAX_REPO_BYTES, 15).await.ok()
}

/// (repo display name, module names). modules.ini + full.txt +
/// name.ini fetched in parallel; cache 600 s, negative cache 60 s.
async fn dlm_repo_modules(st: &Arc<State>, repo: &str) -> (String, Vec<String>) {
    {
        let cache = st.dlm_cache.lock().await;
        if let Some((at, name, modules)) = cache.get(repo) {
            let ttl = if modules.is_empty() { 60 } else { 600 };
            if at.elapsed() < Duration::from_secs(ttl) {
                return (name.clone(), modules.clone());
            }
        }
    }
    let repo_owned = repo.to_string();
    let mut handles = Vec::new();
    for index in ["modules.ini", "full.txt", "name.ini"] {
        let url = format!("{repo_owned}/{index}");
        handles.push(tokio::spawn(async move {
            loader::fetch_text(&url, loader::MAX_REPO_BYTES, 15).await.ok()
        }));
    }
    let mut results: Vec<Option<String>> = Vec::new();
    for handle in handles {
        results.push(handle.await.ok().flatten());
    }
    let mut modules: Vec<String> = Vec::new();
    for text in results.iter().take(2).flatten() {
        for name in parse_repo_list(text) {
            if !modules.iter().any(|m| m.eq_ignore_ascii_case(&name)) {
                modules.push(name);
            }
        }
    }
    let name = results.get(2).cloned().flatten()
        .map(|t| t.lines().next().unwrap_or("").trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| repo.rsplit('/').next().unwrap_or(repo).to_string());
    // name.ini first line can be long markup; cap for forms/lists.
    let name: String = name.chars().take(120).collect();
    st.dlm_cache.lock().await.insert(
        repo.to_string(), (Instant::now(), name.clone(), modules.clone()));
    (name, modules)
}

/// Repo lists for all repos in parallel, repo order preserved.
async fn dlm_all_repo_modules(
    st: &Arc<State>, repos: &[String],
) -> Vec<(String, Vec<String>)> {
    let mut handles = Vec::new();
    for repo in repos {
        let st = Arc::clone(st);
        let repo = repo.clone();
        handles.push(tokio::spawn(async move {
            dlm_repo_modules(&st, &repo).await
        }));
    }
    let mut out = Vec::new();
    for handle in handles {
        out.push(handle.await
            .unwrap_or_else(|_| (String::new(), Vec::new())));
    }
    out
}

fn dlm_outcome(text: String) -> InstallOutcome {
    InstallOutcome {
        text, banner: None, stem: String::new(), display_name: String::new(),
    }
}

/// Install already-fetched module bytes (dlm URL/repo/catalog).
async fn dlm_install_fetched(
    st: &Arc<State>,
    url: &str,
    stem: &str,
    bytes: &[u8],
    prefix: &str,
    lang: &str,
    log: &mut loader::InstallLog,
    progress: Option<&Message>,
) -> InstallOutcome {
    let _guard = st.install_lock.lock().await;
    log.add_key("log_install_mode", &[]);
    match install_module_source(
        st, stem, bytes, prefix, lang, log, Some(url), progress, true)
        .await
    {
        Ok(outcome) => outcome,
        Err(text) => dlm_outcome(loader::truncate_html(&text, 4000)),
    }
}

/// _run_dlm_install URL branch: validate (SSRF), download with cap,
/// install core. Failures use url_exception / url_download_error /
/// install_failed+Install Log templates like the original.
async fn dlm_install_url(
    st: &Arc<State>,
    url: &str,
    stem: &str,
    prefix: &str,
    lang: &str,
    progress: Option<&Message>,
) -> InstallOutcome {
    let mut log = loader::InstallLog::new(lang);
    log.add_key("log_start", &[
        ("action", "ycтaнoвкy"), ("module_name", stem)]);
    log.add_key("log_mode", &[("mode", "ycтaнoвкa")]);
    log.add_key("log_type", &[("type", "URL")]);
    if !loader::valid_stem(stem) {
        return dlm_outcome(loader::loader_str(lang, "url_exception",
            &[("error", "Invalid module name")]));
    }
    if system::SYSTEM_MODULES.iter().any(|m| m.eq_ignore_ascii_case(stem))
        && loader_cfg_bool("loader_protect_system")
    {
        return dlm_outcome(loader::loader_str(
            lang, "system_module_install_attempt",
            &[("module_name", stem)]));
    }
    log.add_key("log_download_url", &[("url", url)]);
    match loader::fetch_https(url, loader::MAX_MODULE_BYTES, 30).await {
        Ok(result) => {
            log.add_key("log_download_success",
                        &[("status", &result.status.to_string())]);
            dlm_install_fetched(st, url, stem, &result.body, prefix, lang,
                                &mut log, progress).await
        }
        Err(loader::FetchError::Http(status)) => {
            log.add_key("log_download_failed",
                        &[("status", &status.to_string())]);
            dlm_outcome(loader::loader_str(lang, "url_download_error",
                &[("status", &status.to_string())]))
        }
        Err(e) => {
            let error: String = e.to_string().chars().take(100).collect();
            log.add_key("log_download_exception", &[("error", &error)]);
            dlm_outcome(loader::loader_str(lang, "url_exception",
                                            &[("error", &error)]))
        }
    }
}

/// -send: download and deliver the .py file with file_sent_caption.
/// With a progress message the file edits that same message
/// (original); without one (catalog form) it is sent as a new
/// message to chat_id and the returned text edits the form.
async fn dlm_send_file(
    client: &Client,
    st: &Arc<State>,
    chat_id: i64,
    url: &str,
    stem: &str,
    lang: &str,
    progress: Option<&Message>,
) -> String {
    let mut log = loader::InstallLog::new(lang);
    log.add_key("log_start", &[
        ("action", "cкaчивaниe"), ("module_name", stem)]);
    log.add_key("log_mode", &[("mode", "oтпpaвкa")]);
    log.add_key("log_type", &[("type", "URL")]);
    if !loader::valid_stem(stem) {
        return loader::loader_str(lang, "url_exception",
                                   &[("error", "Invalid module name")]);
    }
    log.add_key("log_download_url", &[("url", url)]);
    let bytes = match loader::fetch_https(
        url, loader::MAX_MODULE_BYTES, 30).await
    {
        Ok(result) => {
            log.add_key("log_download_success",
                        &[("status", &result.status.to_string())]);
            result.body
        }
        Err(loader::FetchError::Http(status)) => {
            log.add_key("log_download_failed",
                        &[("status", &status.to_string())]);
            return loader::loader_str(lang, "url_download_error",
                &[("status", &status.to_string())]);
        }
        Err(e) => {
            let error: String = e.to_string().chars().take(100).collect();
            log.add_key("log_download_exception", &[("error", &error)]);
            return loader::loader_str(lang, "url_exception",
                                       &[("error", &error)]);
        }
    };
    let source = String::from_utf8_lossy(&bytes).to_string();
    let meta = loader::module_metadata(&source);
    log.add_key("log_getting_metadata", &[]);
    if meta.author != "unknown" {
        log.add_key("log_author", &[("author", &meta.author)]);
    }
    if meta.version != "?.?.?" {
        log.add_key("log_version", &[("version", &meta.version)]);
    }
    log.add_key("log_description",
                &[("description", &meta.description_for(lang))]);
    if let Some(msg) = progress {
        let action = loader::loader_str(lang, "downloading_module", &[]);
        edit(msg, &loader::loader_str(lang, "starting_install",
                                      &[("action", &action)])).await;
    }
    log.add_key("log_saving_for_send", &[]);
    let dir = ensure_modules_dir();
    let path = match loader::write_temp_module(&dir, stem, &bytes) {
        Ok(p) => p,
        Err(e) => {
            return loader::loader_str(lang, "url_exception",
                                       &[("error", &e)]);
        }
    };
    // Upload needs a .py file name: rename temp to a unique send name.
    let send_path = dir.join(format!("_{stem}.send.{}.py",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos()).unwrap_or(0)));
    let path = if std::fs::rename(&path, &send_path).is_ok() {
        send_path
    } else {
        path
    };
    let caption = loader::strip_empty_meta(
        &loader::loader_str(lang, "file_sent_caption", &[
            ("module_name", stem),
            ("description", &meta.description_for(lang)),
            ("version", &meta.version),
            ("author", &meta.author),
            ("size", &bytes.len().to_string()),
        ]),
        &meta.version, &meta.author);
    if let Some(msg) = progress {
        edit(msg, &loader::loader_str(lang, "sending_module",
                                      &[("module_name", stem)])).await;
    }
    let result = async {
        let uploaded = client.upload_file(&path).await
            .map_err(|e| e.to_string())?;
        if let Some(msg) = progress {
            msg.edit(InputMessage::new().html(caption.clone())
                .document(uploaded)).await
                .map_err(|e| e.to_string())?;
        } else {
            let peer_ref = resolve_peer_ref(client, &st.ctx.session,
                &json!({"chat_id": chat_id})).await?;
            client.send_message(peer_ref,
                InputMessage::new().html(caption.clone())
                    .document(uploaded))
                .await.map_err(|e| e.to_string())?;
        }
        Ok::<(), String>(())
    }.await;
    let _ = std::fs::remove_file(&path);
    log.add_key("log_file_sent", &[]);
    match result {
        // In-place file edit already shows the caption; the caller
        // must not edit over it (empty text = done).
        Ok(()) if progress.is_some() => String::new(),
        Ok(()) => loader::loader_str(lang, "sending_module",
                                      &[("module_name", stem)]),
        Err(e) => format!("{} <code>{}</code>",
            loader::emoji("error"), esc(&e)),
    }
}

fn catalog_menu_screen(lang: &str) -> (String, inline::InlineKeyboard) {
    let text = loader::loader_str(lang, "catalog_main_menu", &[]);
    let kb = inline::InlineKeyboard::new()
        .row(vec![inline::InlineButton::callback(
            loader::loader_str(lang, "catalog_install_btn", &[]),
            "catalog_install",
        ).with_style(inline::ButtonStyle::Success)])
        .row(vec![inline::InlineButton::callback(
            loader::loader_str(lang, "catalog_open_btn", &[]),
            "catalog_0_1",
        ).with_style(inline::ButtonStyle::Primary)]);
    (text, kb)
}

async fn catalog_repo_screen(
    st: &Arc<State>,
    repo_idx: usize,
    page: usize,
    lang: &str,
) -> (String, inline::InlineKeyboard) {
    let repos = dlm_repos(st);
    let repo_idx = repo_idx.min(repos.len().saturating_sub(1));
    let repo = &repos[repo_idx];
    let (name, modules) = dlm_repo_modules(st, repo).await;
    let per = 8usize;
    let pages = modules.len().div_ceil(per).max(1);
    let page = page.clamp(1, pages);
    let shown = &modules[(page - 1) * per..(page * per).min(modules.len())];
    let header = if repo_idx == 0 {
        loader::loader_str(lang, "catalog_title",
                           &[("repo_url", repo)]).trim().to_string()
    } else {
        loader::loader_str(lang, "catalog_custom",
            &[("repo_name", &esc(&name)), ("repo_url", repo)])
            .trim().to_string()
    };
    let body = if shown.is_empty() {
        loader::loader_str(lang, "no_modules_catalog", &[])
    } else {
        shown.iter().map(|m| format!("<code>{}</code>", esc(m)))
            .collect::<Vec<_>>().join(" | ")
    };
    let page_text = loader::loader_str(lang, "catalog_page", &[
        ("page", &page.to_string()),
        ("total_pages", &pages.to_string()),
    ]);
    let text = format!(
        "{header}\n<blockquote>{body}</blockquote>\n<blockquote>{page_text}</blockquote>");
    let mut kb = inline::InlineKeyboard::new();
    let mut nav = Vec::new();
    if page > 1 {
        nav.push(inline::InlineButton::callback(
            loader::loader_str(lang, "btn_back", &[]),
            format!("catalog_{repo_idx}_{}", page - 1),
        ).with_style(inline::ButtonStyle::Primary));
    }
    if page < pages {
        nav.push(inline::InlineButton::callback(
            loader::loader_str(lang, "btn_next", &[]),
            format!("catalog_{repo_idx}_{}", page + 1),
        ).with_style(inline::ButtonStyle::Primary));
    }
    if !nav.is_empty() {
        kb = kb.row(nav);
    }
    if repos.len() > 1 {
        kb = kb.row((0..repos.len()).map(|i| {
            inline::InlineButton::callback(
                (i + 1).to_string(), format!("catalog_{i}_1"),
            ).with_style(inline::ButtonStyle::Primary)
        }).collect());
    }
    kb = kb.row(vec![
        switch_btn(
            &loader::loader_str(lang, "catalog_search_repo_btn", &[]),
            &format!("catalog_search {repo_idx} "), "primary"),
        switch_btn(
            &loader::loader_str(lang, "catalog_search_all_btn", &[]),
            "catalog_search all ", "success"),
    ]).row(vec![inline::InlineButton::callback(
        loader::loader_str(lang, "catalog_back_btn", &[]), "catalog_menu",
    ).with_style(inline::ButtonStyle::Primary)]);
    (text, kb)
}

async fn catalog_search_screen(
    st: &Arc<State>,
    pending_id: &str,
    page: usize,
    lang: &str,
) -> Option<(String, inline::InlineKeyboard)> {
    let (query, results) = {
        let map = st.dlm_pending.lock().await;
        let pending = map.get(pending_id)?;
        if pending.created.elapsed() >= Duration::from_secs(300) {
            return None;
        }
        (pending.query.clone(), pending.results.clone())
    };
    let per = 8usize;
    let pages = results.len().div_ceil(per).max(1);
    let page = page.clamp(1, pages);
    let shown = &results[(page - 1) * per..(page * per).min(results.len())];
    let body = if shown.is_empty() {
        loader::loader_str(lang, "catalog_search_empty", &[])
    } else {
        shown.iter().map(|(_, m)| format!("<code>{}</code>", esc(m)))
            .collect::<Vec<_>>().join(" | ")
    };
    let page_text = loader::loader_str(lang, "catalog_page", &[
        ("page", &page.to_string()),
        ("total_pages", &pages.to_string()),
    ]);
    let text = loader::loader_str(lang, "catalog_search_result", &[
        ("query", &esc(&query)), ("body", &body), ("page", &page_text),
    ]);
    let mut kb = inline::InlineKeyboard::new();
    for (offset, (_, name)) in shown.iter().enumerate() {
        let idx = (page - 1) * per + offset;
        kb = kb.row(vec![inline::InlineButton::callback(
            format!("🧩 {name}"),
            format!("dlm_pick_{pending_id}_{idx}"),
        ).with_style(inline::ButtonStyle::Success)]);
    }
    let mut nav = Vec::new();
    if page > 1 {
        nav.push(inline::InlineButton::callback(
            loader::loader_str(lang, "btn_back", &[]),
            format!("catalog_sres_{pending_id}_{}", page - 1),
        ).with_style(inline::ButtonStyle::Primary));
    }
    if page < pages {
        nav.push(inline::InlineButton::callback(
            loader::loader_str(lang, "btn_next", &[]),
            format!("catalog_sres_{pending_id}_{}", page + 1),
        ).with_style(inline::ButtonStyle::Primary));
    }
    nav.push(inline::InlineButton::callback(
        loader::loader_str(lang, "catalog_back_btn", &[]), "catalog_menu",
    ).with_style(inline::ButtonStyle::Primary));
    kb = kb.row(nav);
    Some((text, kb))
}

/// cmd_dlm: bare catalog, -list [name], -send name/URL [repo],
/// name [repo], URL. Install/send finals are the original design.
async fn dlm_cmd_main(
    client: &Client,
    msg: &Message,
    st: &Arc<State>,
    args: &str,
    prefix: &str,
    lang: &str,
) {
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    let tokens: Vec<&str> = args.split_whitespace().collect();
    if tokens.is_empty() {
        if bot_username(st).await.is_none() {
            edit(msg, &loader::loader_str(lang, "dlm_usage",
                                          &[("prefix", prefix)])).await;
            return;
        }
        let (text, kb) = catalog_menu_screen(lang);
        let mut session = inline::FormSession::new(text)
            .with_owner(st.ctx.owner_id())
            .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
            .with_ttl(300)
            .with_keyboard(kb);
        session.data = json!({"system": "catalog"});
        send_form(client, st, chat_id, session, None, false, true).await;
        if api_gate("DeleteMessages").is_ok() {
            let _ = msg.delete().await;
        }
        return;
    }
    edit(msg, &loader::loader_str(lang, "wait", &[])).await;
    let repos = dlm_repos(st);
    if tokens[0] == "-list" {
        if tokens.len() == 1 {
            edit(msg, &loader::loader_str(lang, "dlm_list_loading",
                                          &[])).await;
            let lists = dlm_all_repo_modules(st, &repos).await;
            let mut lines = Vec::new();
            let mut errors = Vec::new();
            for (i, (name, modules)) in lists.iter().enumerate() {
                if modules.is_empty() {
                    errors.push(format!("{}. {}: пycтoй cпиcoк",
                                        i + 1, esc(name)));
                } else {
                    lines.push(format!("<b>{}</b>: {}",
                        esc(name), esc(&modules.join(" | "))));
                }
            }
            let text = if !lines.is_empty() {
                let mut text = loader::loader_str(lang, "dlm_list_title",
                    &[("list", &lines.join("\n"))]);
                if !errors.is_empty() {
                    text += &loader::loader_str(lang, "dlm_list_errors",
                        &[("errors", &errors.join("<br>"))]);
                }
                text
            } else {
                let mut text = loader::loader_str(lang, "dlm_list_failed",
                                                  &[]);
                if !errors.is_empty() {
                    text += &format!(
                        "\n<blockquote expandable>{}</blockquote>",
                        errors.join("<br>"));
                }
                text
            };
            edit(msg, &loader::truncate_html(&text, 4000)).await;
            return;
        }
        let name = strip_py_suffix(tokens[1]);
        edit(msg, &loader::loader_str(lang, "dlm_searching",
                                      &[("module_name", &name)])).await;
        if loader::valid_stem(&name) {
            // Probe repos in parallel, first hit in repo order wins.
            let mut handles = Vec::new();
            for repo in &repos {
                let url = format!("{repo}/{name}.py");
                handles.push(tokio::spawn(async move {
                    loader::fetch_text(&url, loader::MAX_MODULE_BYTES, 15)
                        .await.ok()
                }));
            }
            for (repo, handle) in repos.iter().zip(handles) {
                if let Ok(Some(source)) = handle.await {
                    let meta = loader::module_metadata(&source);
                    edit(msg, &loader::strip_empty_meta(
                        &loader::loader_str(lang, "module_info", &[
                            ("module_name", &name),
                            ("description", &meta.description_for(lang)),
                            ("version", &meta.version),
                            ("author", &meta.author),
                            ("size", &source.len().to_string()),
                            ("repo", repo),
                        ]),
                        &meta.version, &meta.author)).await;
                    return;
                }
            }
        }
        edit(msg, &loader::loader_str(lang, "module_not_found",
                                      &[("module_name", &name)])).await;
        return;
    }
    let (send_only, rest) = if matches!(tokens[0], "-send" | "-s" | "--send") {
        (true, &tokens[1..])
    } else {
        (false, &tokens[..])
    };
    let Some(target) = rest.first() else {
        edit(msg, &loader::loader_str(lang, "dlm_send_usage",
                                      &[("prefix", prefix)])).await;
        return;
    };
    if rest.len() > 2 {
        edit(msg, &loader::loader_str(lang, "dlm_usage",
                                      &[("prefix", prefix)])).await;
        return;
    }
    let repo_index = match rest.get(1) {
        Some(raw) => match raw.parse::<usize>() {
            Ok(i) if i >= 1 && i <= repos.len() => Some(i - 1),
            _ => {
                edit(msg, &loader::loader_str(lang, "dlm_usage",
                                              &[("prefix", prefix)]))
                    .await;
                return;
            }
        },
        None => None,
    };
    let target = target.to_string();
    let lower_target = target.to_lowercase();
    let is_url = lower_target.starts_with("https://")
        || lower_target.starts_with("http://")
        || lower_target.starts_with("raw.githubusercontent.com");
    if is_url {
        let url = if lower_target.starts_with("raw.githubusercontent.com") {
            format!("https://{target}")
        } else {
            target.clone()
        };
        if loader::is_archive_url(&url) && !send_only {
            // Archive pack: Hotaru compat installer (MCUB archive
            // pack loader is not ported; compat rejects non-Hotaru).
            if let Some(py) = &st.py {
                if let Some(outputs) = py.hotaru_compat(
                    "ld", &url, &format!("{prefix}im {url}"), chat_id,
                    st.owner_id(), msg.id() as i64, message_json(msg)).await
                {
                    render_py_outputs(client, msg, st, outputs).await;
                    py.refresh_meta().await;
                    sync_man_meta(st);
                    return;
                }
            }
            edit(msg, &format!("{} <b>Hotaru compat is not loaded</b>",
                tg("5370843963559254781", "😖"))).await;
            return;
        }
        let stem = loader::stem_from_url(&url);
        if send_only {
            let text = dlm_send_file(client, st, chat_id, &url, &stem,
                                     lang, Some(msg)).await;
            if !text.is_empty() {
                edit(msg, &text).await;
            }
        } else {
            let outcome = dlm_install_url(st, &url, &stem, prefix, lang,
                                          Some(msg)).await;
            edit_install_outcome(client, msg, st, &outcome).await;
        }
        return;
    }
    // By name: canonical case from repo lists, choice form on
    // multiple matches, probe-download fallback.
    let name = strip_py_suffix(&target);
    if !loader::valid_stem(&name) {
        edit(msg, &loader::loader_str(lang, "module_not_found_repos",
                                      &[("module_name", &name)])).await;
        return;
    }
    let mut log = loader::InstallLog::new(lang);
    log.add_key("log_start", &[
        ("action", if send_only { "cкaчивaниe" } else { "ycтaнoвкy" }),
        ("module_name", &name),
    ]);
    log.add_key("log_mode",
                &[("mode", if send_only { "oтпpaвкa" } else { "ycтaнoвкa" })]);
    log.add_key("log_type", &[("type", "из peпoзитopия")]);
    let selected: Vec<(usize, String)> = repos.iter().enumerate()
        .filter(|(i, _)| repo_index.map(|want| want == *i).unwrap_or(true))
        .map(|(i, r)| (i, r.clone())).collect();
    let selected_repos: Vec<String> =
        selected.iter().map(|(_, r)| r.clone()).collect();
    log.add_key("log_checking_repos",
                &[("count", &repos.len().to_string())]);
    let lists = dlm_all_repo_modules(st, &selected_repos).await;
    let mut matches: Vec<(String, String)> = Vec::new();
    for ((repo_idx, repo), (_, modules)) in selected.iter().zip(&lists) {
        log.add_key("log_checking_repo", &[
            ("index", &(repo_idx + 1).to_string()), ("repo", repo)]);
        if let Some(found) = modules.iter()
            .find(|m| m.eq_ignore_ascii_case(&name))
        {
            log.add_key("log_found_in_repo", &[]);
            matches.push((repo.clone(), found.clone()));
        } else {
            log.add_key("log_not_found_in_repo", &[]);
        }
    }
    if matches.len() > 1 && bot_username(st).await.is_some() {
        let pending_id = inline::random_hex(6);
        dlm_pending_insert(st, pending_id.clone(), DlmPending {
            kind: "choice".into(),
            query: name.clone(),
            results: matches.clone(),
            send_only,
            chat_id,
            created: Instant::now(),
        }).await;
        let mut rows: Vec<Vec<(String, String, String)>> = Vec::new();
        for (idx, (repo, _)) in matches.iter().enumerate() {
            let repo_idx = repos.iter().position(|r| r == repo)
                .unwrap_or(0);
            let (repo_name, _) = dlm_repo_modules(st, repo).await;
            let label: String = repo_name.chars().take(40).collect();
            rows.push(vec![btn(
                &format!("{}. {label}", repo_idx + 1),
                &format!("dlm_pick_{pending_id}_{idx}"), "")]);
        }
        rows.push(vec![btn(
            &loader::loader_str(lang, "dlm_repo_choice_cancel", &[]),
            &format!("dlm_cancel_{pending_id}"), "")]);
        let action = loader::loader_str(lang,
            if send_only { "dlm_repo_choice_action_send" }
            else { "dlm_repo_choice_action_install" }, &[]);
        let text = loader::loader_str(lang, "dlm_repo_choice_title", &[
            ("module_name", &name), ("action", &action),
        ]);
        let mut session = inline::FormSession::new(text)
            .with_owner(st.ctx.owner_id())
            .with_allow(inline::AllowUser::only(st.ctx.owner_id()))
            .with_ttl(300)
            .with_keyboard(kb_rows(rows));
        session.data = json!({"system": "dlm_choice", "pending": pending_id});
        send_form(client, st, chat_id, session, None, false, true).await;
        if api_gate("DeleteMessages").is_ok() {
            let _ = msg.delete().await;
        }
        return;
    }
    if let Some((repo, canonical)) = matches.first() {
        let url = format!("{repo}/{canonical}.py");
        if send_only {
            let text = dlm_send_file(client, st, chat_id, &url, canonical,
                                     lang, Some(msg)).await;
            if !text.is_empty() {
                edit(msg, &text).await;
            }
        } else {
            match loader::fetch_https(
                &url, loader::MAX_MODULE_BYTES, 30).await
            {
                Ok(result) => {
                    let outcome = dlm_install_fetched(
                        st, &url, canonical, &result.body, prefix, lang,
                        &mut log, Some(msg)).await;
                    edit_install_outcome(client, msg, st, &outcome).await;
                }
                Err(e) => {
                    log.add_key("log_download_exception",
                                &[("error", &e.to_string())]);
                    edit(msg, &log.failed_text()).await;
                }
            }
        }
        return;
    }
    // Not in any list: probe {repo}/{name}.py in repo order.
    for (_, repo) in &selected {
        let url = format!("{repo}/{name}.py");
        if let Ok(result) = loader::fetch_https(
            &url, loader::MAX_MODULE_BYTES, 15).await
        {
            log.add_key("log_found_in_repo", &[]);
            if send_only {
                let text = dlm_send_file(client, st, chat_id, &url, &name,
                                         lang, Some(msg)).await;
                if !text.is_empty() {
                    edit(msg, &text).await;
                }
            } else {
                let outcome = dlm_install_fetched(
                    st, &url, &name, &result.body, prefix, lang,
                    &mut log, Some(msg)).await;
                edit_install_outcome(client, msg, st, &outcome).await;
            }
            return;
        }
    }
    edit(msg, &loader::loader_str(lang, "module_not_found_repos",
                                  &[("module_name", &name)])).await;
}


fn watcher_extra(msg: &Message) -> Json {
    // Full message dict: media/entities/reply/fwd/views, same shape
    // get_messages returns (watcher req merge keeps text/chat/sender).
    message_json(msg)
}


// ------------------------------------------- new form callbacks / switch
// installation (any user), sec (owner), cfg/catalog/dlm/term_exit
// (privileged) callbacks, plus the switch-inline queries behind the
// terminal stdin/next, fcfg edit, catalog search/install buttons.

async fn reload_cfg(st: &Arc<State>) {
    if let Ok(fresh) = load_config() {
        *st.cfg.lock().await = fresh;
    }
}

async fn handle_new_callback(
    bot: &inline::BotApiClient,
    st: &Arc<State>,
    cb: &inline::CallbackEvent,
    prefix: &str,
    lang: &str,
) {
    let ru = lang == "ru";
    let data = cb.data.as_str();
    let target = match (&cb.inline_message_id, cb.chat_id, cb.message_id) {
        (Some(id), _, _) => Some(inline::EditTarget::InlineMessage(id.clone())),
        (None, Some(chat_id), Some(message_id)) => {
            Some(inline::EditTarget::ChatMessage { chat_id, message_id })
        }
        _ => None,
    };
    let edit = |text: String, kb: inline::InlineKeyboard| {
        let bot = bot.clone();
        let target = target.clone();
        async move {
            if let Some(target) = &target {
                let _ = bot.edit_message_text(target, &text, Some("HTML"), Some(&kb)).await;
            }
        }
    };
    let answer = |text: Option<String>, alert: bool| {
        let bot = bot.clone();
        let id = cb.id.clone();
        async move {
            let _ = bot.answer_callback_query(&id, text.as_deref(), alert).await;
        }
    };
    let close_form = |st: &Arc<State>, cb: &inline::CallbackEvent| {
        if let Some(form_id) = &cb.form_id {
            st.inline_shared.forms.remove(form_id);
        }
    };

    if data.starts_with("inst_") {
        if let Some((text, kb)) =
            installation_screen(data, lang, st.ctx.owner_id(), st.ctx.premium())
        {
            edit(text, kb).await;
        }
        answer(None, false).await;
        return;
    }

    if data == "lang_main" || data == "lang_other" {
        let (text, kb) = setlang_screen(data, lang);
        edit(text, kb).await;
        answer(None, false).await;
        return;
    }
    if let Some(locale) = data.strip_prefix("lang_set_") {
        if system::available_langs().iter().any(|l| l == locale) {
            {
                let mut c = st.cfg.lock().await;
                c.language = locale.to_string();
                save_config(&c);
            }
            std::env::set_var("RCUB_LANG", locale);
            if let Some(py) = &st.py {
                let _ = py.set_language(locale).await;
            }
            // cb_lang: lang_changed without the command-path bold.
            let text = format!("{} {}", tg("5902002809573740949", "✅"),
                match locale {
                    "ru" => format!("Язык изменен на: {locale}"),
                    "uk" => format!("Мову змінено на: {locale}"),
                    _ => format!("Language changed to: {locale}"),
                });
            edit(text, inline::InlineKeyboard::new()).await;
        }
        answer(None, false).await;
        return;
    }

    if data == "term_exit" || data.starts_with("term_exit_") {
        let mut stopped = false;
        if let Some(rest) = data.strip_prefix("term_exit_") {
            if let Some((chat, hex)) = rest.rsplit_once('_') {
                if let (Ok(chat_id), Some(slot_name)) =
                    (chat.parse::<i64>(), term_unhex(hex))
                {
                    let slots = st.term_slots.lock().await;
                    if let Some(slot) = slots.get(&(chat_id, slot_name)) {
                        if !*slot.done.lock().unwrap() {
                            slot.kill.notify_waiters();
                            stopped = true;
                        }
                    }
                }
            }
        }
        // cb_stop always answers command_stopped (terminal.py).
        let _ = stopped;
        answer(Some(format!("☑️ {}", system::term_str(lang, "command_stopped"))), false).await;
        return;
    }

    if data.starts_with("sec_") {
        if data == "sec_close" {
            close_form(st, cb);
            if let (Some(chat_id), Some(message_id)) = (cb.chat_id, cb.message_id) {
                let _ = bot.delete_message(chat_id, message_id).await;
            } else {
                edit("✖️".into(), inline::InlineKeyboard::new()).await;
            }
            answer(None, false).await;
            return;
        }
        // sec_cat_<uid>_<cat> / sec_cmds_<uid>_<page> / sec_inl_... /
        // sec_main_<uid> / sec_all_<uid> / sec_none_<uid> /
        // sec_tcmd_<uid>_<cmd> / sec_tinl_<uid>_<cmd>
        let mut parts = data.splitn(3, '_');
        let _sec = parts.next();
        let action = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("");
        let (uid, tail) = match rest.split_once('_') {
            Some((u, t)) => (u.parse::<i64>().unwrap_or(0), t.to_string()),
            None => (rest.parse::<i64>().unwrap_or(0), String::new()),
        };
        match action {
            "main" => {
                let (text, kb) = sec_screen(uid, lang);
                edit(text, kb).await;
            }
            "cmds" | "inl" => {
                let page: usize = tail.parse().unwrap_or(0);
                let (text, kb) = sec_list_screen(st, uid, page, action == "inl", lang);
                edit(text, kb).await;
            }
            "cat" => {
                let mut cfg = read_config_value();
                let on = !sec_state(&cfg, uid, &tail);
                let (module_cmds, inline_cmds) = sec_snapshot(st);
                sec_apply_category(&mut cfg, uid, &tail, on, &module_cmds, &inline_cmds);
                write_config_value(&cfg);
                reload_cfg(st).await;
                let (text, kb) = sec_screen(uid, lang);
                edit(text, kb).await;
            }
            "all" => {
                let mut cfg = read_config_value();
                let (module_cmds, inline_cmds) = sec_snapshot(st);
                for cat in SEC_CATEGORIES {
                    sec_apply_category(&mut cfg, uid, cat.key, true, &module_cmds, &inline_cmds);
                }
                write_config_value(&cfg);
                reload_cfg(st).await;
                let (text, kb) = sec_screen(uid, lang);
                edit(text, kb).await;
            }
            "none" => {
                let mut cfg = read_config_value();
                for cat in SEC_CATEGORIES {
                    sec_apply_category(&mut cfg, uid, cat.key, false, &[], &[]);
                }
                // Original quirk: deny-all wipes every personal rule.
                if let Some(obj) = cfg.get_mut("personal_rules")
                    .and_then(Json::as_object_mut)
                {
                    obj.remove(&uid.to_string());
                }
                write_config_value(&cfg);
                reload_cfg(st).await;
                let (text, kb) = sec_screen(uid, lang);
                edit(text, kb).await;
            }
            "tcmd" | "tinl" => {
                let cmd = tail.clone();
                let mut cfg = read_config_value();
                let inline_list = action == "tinl";
                let marker = if inline_list { "inline" } else { "cmd" };
                let target_name = if inline_list {
                    format!("inline:{cmd}")
                } else {
                    format!("userbot:{cmd}")
                };
                let key = uid.to_string();
                let mut rules: Vec<Json> = cfg.get("personal_rules")
                    .and_then(|p| p.get(&key))
                    .and_then(Json::as_array).cloned().unwrap_or_default();
                let has = rules.iter().any(|r| {
                    r.get("sec_access").and_then(Json::as_str) == Some(marker)
                        && r.get("target").and_then(Json::as_str) == Some(&target_name)
                });
                let base_on = if inline_list {
                    sec_state(&cfg, uid, "inline")
                } else {
                    sec_cmd_state(&cfg, uid, &cmd)
                };
                let on = if has { false } else { !base_on };
                rules.retain(|r| !(r.get("sec_access").and_then(Json::as_str) == Some(marker)
                    && r.get("target").and_then(Json::as_str) == Some(&target_name)));
                if on {
                    rules.push(json!({
                        "type": "command", "target": target_name,
                        "allow": "all", "sec_access": marker,
                    }));
                }
                if cfg.get("personal_rules").is_none() {
                    cfg["personal_rules"] = json!({});
                }
                if rules.is_empty() {
                    if let Some(obj) = cfg["personal_rules"].as_object_mut() {
                        obj.remove(&key);
                    }
                } else {
                    cfg["personal_rules"][&key] = Json::Array(rules);
                }
                if !inline_list {
                    if cfg.get("trusted_cmd_access").is_none() {
                        cfg["trusted_cmd_access"] = json!({});
                    }
                    if cfg["trusted_cmd_access"].get(&key).is_none() {
                        cfg["trusted_cmd_access"][&key] = json!({});
                    }
                    cfg["trusted_cmd_access"][&key][&cmd] = json!(on);
                }
                write_config_value(&cfg);
                reload_cfg(st).await;
                // Stay on the same list page the button came from.
                let names_len = if inline_list {
                    st.inline_shared.inline_handlers.list().len()
                } else {
                    all_command_names(st).len()
                };
                let names: Vec<String> = if inline_list {
                    st.inline_shared.inline_handlers.list().iter()
                        .map(|h| h.pattern.clone()).collect()
                } else {
                    all_command_names(st)
                };
                let _ = names_len;
                let page = names.iter().position(|n| n == &cmd)
                    .map(|i| i / 10).unwrap_or(0);
                let (text, kb) = sec_list_screen(st, uid, page, inline_list, lang);
                edit(text, kb).await;
            }
            _ => {}
        }
        answer(None, false).await;
        return;
    }

    if data.starts_with("cfg_") {
        // Rich screens (key views) edit via MTProto rich_message like
        // config.py edit_rich; plain screens via Bot API. A plain edit
        // of rich HTML goes through parse_rich_form so no raw <p> leaks.
        let cfg_edit = |text: String, kb: inline::InlineKeyboard, rich: bool| {
            let bot = bot.clone();
            let target = target.clone();
            let inline_id = cb.inline_message_id.clone();
            let st = Arc::clone(st);
            async move {
                if rich {
                    if let Some(id) = &inline_id {
                        if rich_edit_inline_kb(&st, id, &text, &kb).await {
                            return;
                        }
                    }
                }
                if let Some(target) = &target {
                    let plain = if rich {
                        inline::parse_rich_form(&text).text_html
                    } else {
                        text
                    };
                    if bot
                        .edit_message_text(target, &plain, Some("HTML"), Some(&kb))
                        .await
                        .is_err()
                        && plain.chars().count() > 4000
                    {
                        // Telegram 4096 fallback render only;
                        // the stored value stays whole.
                        let _ = bot
                            .edit_message_text(
                                target,
                                &loader::truncate_html(&plain, 4000),
                                Some("HTML"),
                                Some(&kb),
                            )
                            .await;
                    }
                }
            }
        };
        // msg_manager.save_event equivalent: remember which inline
        // message shows each key view, so a switch-inline fcfg set
        // can redraw that same form from the live config at once
        // instead of leaving the old value until re-entry. Bool /
        // reset callbacks re-render the key view on the same
        // message, so they refresh the mapping too.
        if let Some(inline_id) = &cb.inline_message_id {
            let screen_data = if data.starts_with("cfg_view_")
                || data.starts_with("cfg_mview_")
                || data.starts_with("cfg_reveal_")
            {
                Some(data.to_string())
            } else if let Some(idx) = data.strip_prefix("cfg_bool_") {
                Some(format!("cfg_view_{idx}"))
            } else if let Some(rest) = data
                .strip_prefix("cfg_mbool_")
                .or_else(|| data.strip_prefix("cfg_mreset_"))
            {
                Some(format!("cfg_mview_{rest}"))
            } else {
                None
            };
            if let Some(screen_data) = screen_data {
                cfg_remember_form_message(&screen_data, inline_id);
            }
        }
        if data == "cfg_close" {
            close_form(st, cb);
            if let (Some(chat_id), Some(message_id)) = (cb.chat_id, cb.message_id) {
                let _ = bot.delete_message(chat_id, message_id).await;
            } else {
                edit("✖️".into(), inline::InlineKeyboard::new()).await;
            }
            answer(None, false).await;
            return;
        }
        if let Some(filter) = data.strip_prefix("cfg_mfilter_") {
            if matches!(filter, "all" | "core" | "user") {
                let mut cfg = read_config_value();
                if cfg.get("module_configs").is_none() {
                    cfg["module_configs"] = json!({});
                }
                if cfg["module_configs"].get("config").is_none() {
                    cfg["module_configs"]["config"] = json!({});
                }
                cfg["module_configs"]["config"]["module_filter"] = json!(filter);
                write_config_value(&cfg);
                reload_cfg(st).await;
            }
            if let Some((text, kb, rich)) = cfg_screen("cfg_modules_0", prefix, lang) {
                cfg_edit(text, kb, rich).await;
            }
            answer(None, false).await;
            return;
        }
        if let Some(idx) = data.strip_prefix("cfg_bool_")
            .and_then(|n| n.parse::<usize>().ok())
        {
            let keys = cfg_kernel_keys();
            let mut new_value: Option<bool> = None;
            if let Some(key) = keys.get(idx) {
                if cfg_sensitive(key) {
                    answer(Some(if ru {
                        "🔒 Чувствительный ключ".into()
                    } else { "🔒 Sensitive key".into() }), true).await;
                    return;
                }
                let mut cfg = read_config_value();
                if let Some(b) = cfg.get(key).and_then(Json::as_bool) {
                    cfg[key] = json!(!b);
                    write_config_value(&cfg);
                    reload_cfg(st).await;
                    new_value = Some(!b);
                }
            }
            // config.py cfg_bool_toggle_: plain edit, reduced buttons
            // [toggle] [delete] [back] (no refresh/close).
            if let (Some(key), Some(b)) = (keys.get(idx), new_value) {
                let text = system::cfg_key_text(None, key, false, lang)
                    .unwrap_or_default();
                let kb = inline::InlineKeyboard::new()
                    .row(vec![inline::InlineButton::callback(
                        if b {
                            if ru { "❌ Установить false" } else { "❌ Set false" }
                        } else if ru { "✅ Установить true" } else { "✅ Set true" },
                        format!("cfg_bool_{idx}"),
                    ).with_style(if b {
                        inline::ButtonStyle::Danger
                    } else {
                        inline::ButtonStyle::Success
                    })])
                    .row(vec![inline::InlineButton::callback(
                        if ru { "🗑️ Удалить" } else { "🗑️ Delete" },
                        format!("cfg_del_{idx}"),
                    ).with_style(inline::ButtonStyle::Danger)])
                    .row(vec![inline::InlineButton::callback(
                        if ru { "🔙 Назад" } else { "🔙 Back" },
                        format!("cfg_kernel_{}", idx / 16),
                    )]);
                cfg_edit(text, kb, false).await;
                answer(
                    Some(if ru {
                        format!("✅ Изменено на {b}")
                    } else {
                        format!("✅ Changed to {b}")
                    }),
                    false,
                ).await;
            } else {
                answer(None, false).await;
            }
            return;
        }
        if let Some(idx) = data.strip_prefix("cfg_del_")
            .and_then(|n| n.parse::<usize>().ok())
        {
            let keys = cfg_kernel_keys();
            if let Some(key) = keys.get(idx) {
                if system::is_protected_config_key(key) {
                    answer(Some(if ru {
                        "❌ Этот ключ защищён".into()
                    } else { "❌ This key is protected".into() }), true).await;
                    return;
                }
                let mut cfg = read_config_value();
                if let Some(obj) = cfg.as_object_mut() {
                    obj.remove(key);
                }
                write_config_value(&cfg);
                reload_cfg(st).await;
                cfg_forget_form_message(&format!("cfg_view_{idx}"));
            }
            if let Some((text, kb, rich)) =
                cfg_screen(&format!("cfg_kernel_{}", idx / 16), prefix, lang)
            {
                cfg_edit(text, kb, rich).await;
            }
            answer(None, false).await;
            return;
        }
        if let Some(rest) = data.strip_prefix("cfg_mbool_") {
            if let Some((midx, kidx)) = rest.split_once('_') {
                if let (Ok(midx), Ok(kidx)) =
                    (midx.parse::<usize>(), kidx.parse::<usize>())
                {
                    let names = cfg_module_names();
                    let mut changed: Option<bool> = None;
                    if let Some(module) = names.get(midx) {
                        let keys = cfg_module_keys(module);
                        if let Some(key) = keys.get(kidx) {
                            // Stored value or schema default: a bool
                            // that was never saved still toggles.
                            let current = system::cfg_module_key_value(module, key)
                                .and_then(|v| v.as_bool());
                            if let Some(b) = current {
                                let mut cfg = read_config_value();
                                if cfg.get("module_configs").is_none() {
                                    cfg["module_configs"] = json!({});
                                }
                                if cfg["module_configs"].get(module).is_none() {
                                    cfg["module_configs"][module] = json!({});
                                }
                                cfg["module_configs"][module][key] = json!(!b);
                                write_config_value(&cfg);
                                reload_cfg(st).await;
                                changed = Some(!b);
                            }
                        }
                    }
                    if let Some((text, kb, rich)) = cfg_screen(
                        &format!("cfg_mview_{midx}_{kidx}"), prefix, lang)
                    {
                        cfg_edit(text, kb, rich).await;
                    }
                    answer(
                        changed.map(|b| {
                            if ru {
                                format!("✅ Изменено на {b}")
                            } else {
                                format!("✅ Changed to {b}")
                            }
                        }),
                        false,
                    ).await;
                    return;
                }
            }
            answer(None, false).await;
            return;
        }
        if let Some(rest) = data.strip_prefix("cfg_mreset_") {
            if let Some((midx, kidx)) = rest.split_once('_') {
                if let (Ok(midx), Ok(kidx)) =
                    (midx.parse::<usize>(), kidx.parse::<usize>())
                {
                    let names = cfg_module_names();
                    if let Some(module) = names.get(midx) {
                        let keys = cfg_module_keys(module);
                        if let Some(key) = keys.get(kidx) {
                            if let Some((_, default_raw)) =
                                system::module_config_defaults(module)
                                    .into_iter()
                                    .find(|(k, _)| k == key)
                            {
                                let default = system::parse_config_value(default_raw);
                                let mut cfg = read_config_value();
                                if cfg.get("module_configs").is_none() {
                                    cfg["module_configs"] = json!({});
                                }
                                if cfg["module_configs"].get(module).is_none() {
                                    cfg["module_configs"][module] = json!({});
                                }
                                cfg["module_configs"][module][key] =
                                    serde_json::from_str(&default.stringify())
                                        .unwrap_or(Json::Null);
                                write_config_value(&cfg);
                                reload_cfg(st).await;
                            }
                        }
                    }
                    if let Some((text, kb, rich)) = cfg_screen(
                        &format!("cfg_mview_{midx}_{kidx}"), prefix, lang)
                    {
                        cfg_edit(text, kb, rich).await;
                    }
                    answer(
                        Some(if ru {
                            "♻️ Сброшено на default".into()
                        } else {
                            "♻️ Reset to default".into()
                        }),
                        true,
                    ).await;
                    return;
                }
            }
            answer(None, false).await;
            return;
        }
        // Long value by message (📝 buttons): arm the pending
        // capture and turn the form into the prompt screen.
        // Owner only -- capture lives in the owner message path.
        if let Some(back_data) = data.strip_prefix("cfg_longcancel_") {
            if cfg_pending_peek()
                .map(|p| p.from_id == cb.from_id)
                .unwrap_or(false)
            {
                cfg_pending_clear();
            }
            if let Some((text, kb, rich)) = cfg_screen(back_data, prefix, lang) {
                cfg_edit(text, kb, rich).await;
            }
            answer(
                Some(if ru {
                    "❌ Отменено".into()
                } else {
                    "❌ Cancelled".into()
                }),
                false,
            )
            .await;
            return;
        }
        let long_target: Option<(Option<String>, String, String, String)> =
            if let Some(idx) = data
                .strip_prefix("cfg_long_")
                .and_then(|n| n.parse::<usize>().ok())
            {
                cfg_kernel_keys().get(idx).map(|key| {
                    (None, key.clone(), format!("cfg_view_{idx}"), "set".into())
                })
            } else if let Some(rest) = data.strip_prefix("cfg_llong_") {
                rest.split_once('_').and_then(|(op, idx)| {
                    let idx: usize = idx.parse().ok()?;
                    let key = cfg_kernel_keys().get(idx)?.clone();
                    let value = read_config_value().get(&key).cloned()?;
                    let action = match (value.is_array(), op) {
                        (true, "add") => "list_add",
                        (true, "set") => "list_set",
                        (false, "add") => "dict_add",
                        (false, "set") => "dict_set",
                        _ => return None,
                    };
                    Some((None, key, format!("cfg_view_{idx}"), action.into()))
                })
            } else if let Some(rest) = data.strip_prefix("cfg_mlong_") {
                rest.split_once('_').and_then(|(midx, kidx)| {
                    let midx: usize = midx.parse().ok()?;
                    let kidx: usize = kidx.parse().ok()?;
                    let module = cfg_module_names().get(midx)?.clone();
                    let key = cfg_module_keys(&module).get(kidx)?.clone();
                    Some((
                        Some(module),
                        key,
                        format!("cfg_mview_{midx}_{kidx}"),
                        "set".into(),
                    ))
                })
            } else if let Some(rest) = data.strip_prefix("cfg_mllong_") {
                let mut it = rest.splitn(3, '_');
                match (it.next(), it.next(), it.next()) {
                    (Some(op), Some(midx), Some(kidx)) => (|| {
                        let midx: usize = midx.parse().ok()?;
                        let kidx: usize = kidx.parse().ok()?;
                        let module = cfg_module_names().get(midx)?.clone();
                        let key = cfg_module_keys(&module).get(kidx)?.clone();
                        let value = fcfg_current_value(Some(&module), &key)?;
                        let action = match (value.is_array(), op) {
                            (true, "add") => "list_add",
                            (true, "set") => "list_set",
                            (false, "add") => "dict_add",
                            (false, "set") => "dict_set",
                            _ => return None,
                        };
                        Some((
                            Some(module),
                            key,
                            format!("cfg_mview_{midx}_{kidx}"),
                            action.into(),
                        ))
                    })(),
                    _ => None,
                }
            } else {
                None
            };
        if data.starts_with("cfg_long_")
            || data.starts_with("cfg_llong_")
            || data.starts_with("cfg_mlong_")
            || data.starts_with("cfg_mllong_")
        {
            let Some((module, key, back_data, action)) = long_target else {
                answer(
                    Some(if ru {
                        "❌ Ключ не найден".into()
                    } else {
                        "❌ Key not found".into()
                    }),
                    true,
                )
                .await;
                return;
            };
            if cb.from_id != st.ctx.owner_id() {
                answer(
                    Some(if ru {
                        "🔒 Длинный ввод — только для владельца".into()
                    } else {
                        "🔒 Long input is owner-only".into()
                    }),
                    true,
                )
                .await;
                return;
            }
            if module.is_none() && system::is_protected_config_key(&key) {
                answer(
                    Some(if ru {
                        "❌ Этот ключ защищён".into()
                    } else {
                        "❌ This key is protected".into()
                    }),
                    true,
                )
                .await;
                return;
            }
            let chat_id = cb.chat_id.or_else(|| {
                cb.inline_message_id
                    .as_deref()
                    .and_then(inline::InlineMessageId::parse)
                    .and_then(|id| id.owner_id)
                    .and_then(|owner| {
                        if owner < 0 {
                            Some(-1_000_000_000_000i64 + owner)
                        } else if owner == cb.from_id {
                            Some(owner)
                        } else {
                            None
                        }
                    })
            });
            let pending = CfgPending {
                module,
                key,
                back_data: back_data.clone(),
                action,
                chat_id,
                from_id: cb.from_id,
                expires: Instant::now() + CFG_PENDING_TTL,
            };
            if let Some(inline_id) = &cb.inline_message_id {
                cfg_remember_form_message(&back_data, inline_id);
            }
            let (text, kb) = cfg_long_prompt(&pending, prefix, lang);
            cfg_pending_arm(pending);
            cfg_edit(text, kb, false).await;
            answer(
                Some(if ru {
                    "📝 Отправь значение следующим сообщением".into()
                } else {
                    "📝 Send the value as your next message".into()
                }),
                false,
            )
            .await;
            return;
        }
        if let Some((text, kb, rich)) = cfg_screen(data, prefix, lang) {
            cfg_edit(text, kb, rich).await;
            if data.starts_with("cfg_reveal_") {
                answer(Some("👁️ Значение раскрыто".into()), false).await;
                return;
            }
        }
        answer(None, false).await;
        return;
    }

    if data == "catalog_menu" {
        let (text, kb) = catalog_menu_screen(lang);
        edit(text, kb).await;
        answer(None, false).await;
        return;
    }
    if data == "catalog_install" {
        let text = loader::loader_str(lang, "catalog_install_menu", &[]);
        let kb = inline::InlineKeyboard::new()
            .row(vec![switch_btn(
                &loader::loader_str(lang, "catalog_install_input_btn", &[]),
                "catalog_install_input ", "success")])
            .row(vec![inline::InlineButton::callback(
                loader::loader_str(lang, "catalog_back_btn", &[]),
                "catalog_menu",
            ).with_style(inline::ButtonStyle::Primary)]);
        edit(text, kb).await;
        answer(None, false).await;
        return;
    }
    if let Some(rest) = data.strip_prefix("catalog_sres_") {
        if let Some((pending_id, page)) = rest.rsplit_once('_') {
            let page: usize = page.parse().unwrap_or(1);
            match catalog_search_screen(st, pending_id, page, lang).await {
                Some((text, kb)) => edit(text, kb).await,
                None => {
                    answer(Some(if ru {
                        "Сессия устарела".into()
                    } else { "Session expired".into() }), true).await;
                    return;
                }
            }
        }
        answer(None, false).await;
        return;
    }
    if let Some(rest) = data.strip_prefix("catalog_") {
        if let Some((repo, page)) = rest.split_once('_') {
            if let (Ok(repo), Ok(page)) =
                (repo.parse::<usize>(), page.parse::<usize>())
            {
                let (text, kb) = catalog_repo_screen(st, repo, page, lang).await;
                edit(text, kb).await;
            }
        }
        answer(None, false).await;
        return;
    }
    if let Some(pending_id) = data.strip_prefix("dlm_cancel_") {
        st.dlm_pending.lock().await.remove(pending_id);
        close_form(st, cb);
        edit(if ru { "✖️ Отменено".into() } else { "✖️ Cancelled".into() },
            inline::InlineKeyboard::new()).await;
        answer(None, false).await;
        return;
    }
    if let Some(rest) = data.strip_prefix("dlm_pick_") {
        if let Some((pending_id, idx)) = rest.rsplit_once('_') {
            match dlm_pending_take(st, pending_id).await {
                Some(pending) => {
                    let idx: usize = idx.parse().unwrap_or(usize::MAX);
                    if let Some((repo, name)) = pending.results.get(idx) {
                        let url = format!("{repo}/{name}.py");
                        edit(loader::loader_str(lang, "wait", &[]),
                            inline::InlineKeyboard::new()).await;
                        let text = if pending.send_only {
                            dlm_send_file(&st.client, st, pending.chat_id,
                                &url, name, lang, None).await
                        } else {
                            dlm_install_url(st, &url, name, prefix, lang,
                                            None).await.text
                        };
                        edit(text, inline::InlineKeyboard::new()).await;
                    } else {
                        answer(Some(loader::loader_str(
                            lang, "catalog_search_expired", &[])),
                            true).await;
                        return;
                    }
                }
                None => {
                    answer(Some(loader::loader_str(
                        lang, "catalog_search_expired", &[])), true).await;
                    return;
                }
            }
        }
        answer(None, false).await;
        return;
    }
    answer(None, false).await;
}

/// fcfg inline confirm cache (config.py `fcfg_confirm_<id>`, ttl 300):
/// switch-inline articles carry only the confirm id as result id.
#[derive(Clone)]
struct FcfgConfirm {
    action: String,
    module: Option<String>,
    key: String,
    value: Json,
    subkey: Option<String>,
    index: Option<usize>,
    back_data: String,
}

static FCFG_CONFIRMS: std::sync::Mutex<Option<HashMap<String, FcfgConfirm>>> =
    std::sync::Mutex::new(None);

/// Long cfg value by plain message (switch-inline is Telegram-
/// capped at ~256 chars, so a long HTML info_custom_text cannot
/// be typed into the Edit query at all): the 📝 button in the
/// key view arms ONE pending capture; the owner's next own
/// message in the same chat (when the chat is known) becomes
/// the value whole -- up to Telegram's 4096-char message limit,
/// the only bound left. Rules, by design:
/// - owner only (the capture lives in the owner command path;
///   sudo/admin pressing the button get an alert, because their
///   messages never reach that path);
/// - 5-minute TTL, checked lazily on the next message/callback
///   (an expired pending simply stops capturing);
/// - a message starting with the command prefix cancels the
///   pending and runs as a command (a value that must start
///   with the prefix can be sent with a leading space -- the
///   typed parse trims it);
/// - the exact word «отмена»/«cancel» cancels;
/// - foreign messages never capture (owner path only), media /
///   empty messages and messages in other chats leave the
///   pending armed;
/// - a validation error keeps the pending armed for a retry;
/// - a new 📝 press replaces the previous pending.
#[derive(Clone)]
struct CfgPending {
    module: Option<String>,
    key: String,
    back_data: String,
    /// "set" | "list_add" | "list_set" | "dict_add" | "dict_set"
    action: String,
    chat_id: Option<i64>,
    from_id: i64,
    expires: Instant,
}

const CFG_PENDING_TTL: Duration = Duration::from_secs(300);

static CFG_PENDING: std::sync::Mutex<Option<CfgPending>> =
    std::sync::Mutex::new(None);

fn cfg_pending_arm(pending: CfgPending) {
    *CFG_PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(pending);
}

fn cfg_pending_peek() -> Option<CfgPending> {
    let mut guard = CFG_PENDING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = guard.as_ref() {
        if Instant::now() >= p.expires {
            *guard = None;
        }
    }
    guard.clone()
}

fn cfg_pending_clear() {
    *CFG_PENDING.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[derive(Debug, PartialEq)]
enum CfgPendingDecision {
    Capture,
    Cancel,
    Command,
}

fn cfg_pending_decision(text: &str, prefix: &str) -> CfgPendingDecision {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("отмена")
        || trimmed.eq_ignore_ascii_case("cancel")
    {
        return CfgPendingDecision::Cancel;
    }
    if !prefix.is_empty() && text.starts_with(prefix) {
        return CfgPendingDecision::Command;
    }
    CfgPendingDecision::Capture
}

/// Rebuild href premium emoji from the message's CustomEmoji
/// entities (UTF-16 offsets, like every Telegram entity), so a
/// value sent with real premium emoji is stored in the same
/// `<a href="tg://emoji?id=N">fallback</a>` form the cfg switch
/// path stores. Raw HTML typed as text passes through untouched.
fn cfg_value_from_message(text: &str, custom_emoji: &[(i32, i32, i64)]) -> String {
    if custom_emoji.is_empty() {
        return text.to_string();
    }
    // UTF-16 offset -> byte offset map (offset of each char).
    let mut byte_of_utf16: HashMap<usize, usize> = HashMap::new();
    let mut u16_pos = 0usize;
    for (byte_pos, ch) in text.char_indices() {
        byte_of_utf16.insert(u16_pos, byte_pos);
        u16_pos += ch.len_utf16();
    }
    byte_of_utf16.insert(u16_pos, text.len());
    let mut spans: Vec<(usize, usize, i64)> = custom_emoji
        .iter()
        .filter_map(|(offset, length, id)| {
            let start = *byte_of_utf16.get(&(*offset as usize))?;
            let end = *byte_of_utf16
                .get(&((*offset + *length) as usize))?;
            (start < end).then_some((start, end, *id))
        })
        .collect();
    spans.sort();
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    for (start, end, id) in spans {
        if start < pos {
            continue;
        }
        out.push_str(&text[pos..start]);
        out.push_str(&format!(
            "<a href=\"tg://emoji?id={id}\">{}</a>",
            &text[start..end]
        ));
        pos = end;
    }
    out.push_str(&text[pos..]);
    out
}

/// Pending message -> the same FcfgConfirm the switch-inline
/// article would mint, with the same typing/validation:
/// set = fcfg_parse_typed against the current value (a string
/// key keeps the message whole, HTML and href emoji included);
/// list_add/dict values = fcfg_parse_plain; list_set takes
/// «<index> <value>», dict_add/dict_set «<subkey> <value>»,
/// exactly like the fcfg inline grammar.
fn cfg_pending_confirm(
    pending: &CfgPending,
    raw: &str,
    lang: &str,
) -> Result<FcfgConfirm, String> {
    let ru = lang == "ru";
    let current = fcfg_current_value(pending.module.as_deref(), &pending.key);
    let confirm = |value: Json, subkey: Option<String>, index: Option<usize>| {
        FcfgConfirm {
            action: pending.action.clone(),
            module: pending.module.clone(),
            key: pending.key.clone(),
            value,
            subkey,
            index,
            back_data: pending.back_data.clone(),
        }
    };
    match pending.action.as_str() {
        "set" => {
            let value_str = system::strip_formatting(raw);
            let value = fcfg_parse_typed(&value_str, current.as_ref())
                .map_err(|_| {
                    if ru {
                        "❌ Ошибка валидации значения".to_string()
                    } else {
                        "❌ Value validation error".to_string()
                    }
                })?;
            Ok(confirm(value, None, None))
        }
        "list_add" => Ok(confirm(
            fcfg_parse_plain(&system::strip_formatting(raw)),
            None,
            None,
        )),
        "list_set" => {
            let mut it = raw.trim().splitn(2, char::is_whitespace);
            let index: usize = it
                .next()
                .and_then(|n| n.trim().parse().ok())
                .ok_or_else(|| {
                    if ru {
                        "❌ Формат: <индекс> <значение>".to_string()
                    } else {
                        "❌ Format: <index> <value>".to_string()
                    }
                })?;
            let value_str = it.next().map(str::trim).filter(|v| !v.is_empty())
                .ok_or_else(|| {
                    if ru {
                        "❌ Формат: <индекс> <значение>".to_string()
                    } else {
                        "❌ Format: <index> <value>".to_string()
                    }
                })?;
            let len = current
                .as_ref()
                .and_then(Json::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            if index >= len {
                return Err(if ru {
                    format!("❌ Индекс {index} вне списка (длина {len})")
                } else {
                    format!("❌ Index {index} out of list (len {len})")
                });
            }
            Ok(confirm(
                fcfg_parse_plain(&system::strip_formatting(value_str)),
                None,
                Some(index),
            ))
        }
        "dict_add" | "dict_set" => {
            let mut it = raw.trim().splitn(2, char::is_whitespace);
            let subkey = it.next().map(str::trim).filter(|v| !v.is_empty());
            let value_str = it.next().map(str::trim).filter(|v| !v.is_empty());
            let (Some(subkey), Some(value_str)) = (subkey, value_str) else {
                return Err(if ru {
                    "❌ Формат: <ключ> <значение>".to_string()
                } else {
                    "❌ Format: <key> <value>".to_string()
                });
            };
            Ok(confirm(
                fcfg_parse_plain(&system::strip_formatting(value_str)),
                Some(subkey.to_string()),
                None,
            ))
        }
        _ => Err("❌ unknown pending action".into()),
    }
}

/// Prompt screen shown in the cfg form after the 📝 press.
fn cfg_long_prompt(
    pending: &CfgPending,
    prefix: &str,
    lang: &str,
) -> (String, inline::InlineKeyboard) {
    let ru = lang == "ru";
    let scope = match &pending.module {
        Some(m) => format!("{m}.{}", pending.key),
        None => pending.key.clone(),
    };
    let format_hint = match pending.action.as_str() {
        "list_set" => {
            if ru {
                "\nФормат: <code>&lt;индекс&gt; &lt;значение&gt;</code>"
            } else {
                "\nFormat: <code>&lt;index&gt; &lt;value&gt;</code>"
            }
        }
        "dict_add" | "dict_set" => {
            if ru {
                "\nФормат: <code>&lt;ключ&gt; &lt;значение&gt;</code>"
            } else {
                "\nFormat: <code>&lt;key&gt; &lt;value&gt;</code>"
            }
        }
        _ => "",
    };
    let text = if ru {
        format!(
            "{} <b>Длинное значение</b> для <code>{}</code>\nОтправь следующим сообщением в этот чат — оно запишется целиком (до 4096 символов, HTML и premium emoji можно).{format_hint}\n<blockquote>Жду 5 минут. Отмена: кнопка ниже, слово «отмена» или любая команда с префиксом <code>{}</code>.</blockquote>",
            tg("5334882760735598374", "📝"),
            esc(&scope),
            esc(prefix),
        )
    } else {
        format!(
            "{} <b>Long value</b> for <code>{}</code>\nSend it as your next message in this chat -- it is stored whole (up to 4096 chars, HTML and premium emoji welcome).{format_hint}\n<blockquote>Waiting 5 minutes. Cancel: the button below, the word \"cancel\", or any command with the <code>{}</code> prefix.</blockquote>",
            tg("5334882760735598374", "📝"),
            esc(&scope),
            esc(prefix),
        )
    };
    let kb = inline::InlineKeyboard::new().row(vec![
        inline::InlineButton::callback(
            if ru { "❌ Отмена" } else { "❌ Cancel" },
            format!("cfg_longcancel_{}", pending.back_data),
        )
        .with_style(inline::ButtonStyle::Danger),
    ]);
    (text, kb)
}

/// Redraw every saved cfg form message showing `back_data` from
/// the live config (same msg_manager redraw as a chosen fcfg).
async fn cfg_redraw_saved_forms(
    st: &Arc<State>,
    back_data: &str,
    prefix: &str,
    lang: &str,
) {
    let saved_ids = cfg_saved_form_messages(back_data);
    if saved_ids.is_empty() {
        return;
    }
    let Some(token) = st.cfg.lock().await.inline_bot_token.clone() else {
        return;
    };
    let Some((text, kb, rich)) = cfg_screen(back_data, prefix, lang) else {
        return;
    };
    let bot = inline::BotApiClient::new(token);
    for saved_id in &saved_ids {
        cfg_edit_inline_message(&bot, st, saved_id, &text, &kb, rich).await;
    }
}

/// Owner-message capture for an armed long-value pending.
/// Returns true when the message was consumed (applied, cancel
/// word, or validation error with the pending kept armed).
async fn cfg_pending_capture(
    msg: &Message,
    st: &Arc<State>,
    prefix: &str,
    lang: &str,
) -> bool {
    let Some(pending) = cfg_pending_peek() else {
        return false;
    };
    if msg.via_bot_id().is_some() {
        return false;
    }
    let chat_id = msg.peer_id().bot_api_dialog_id().unwrap_or(0);
    if let Some(want) = pending.chat_id {
        if want != chat_id {
            return false;
        }
    }
    let text = msg.text().to_string();
    if text.trim().is_empty() {
        return false;
    }
    match cfg_pending_decision(&text, prefix) {
        CfgPendingDecision::Command => {
            cfg_pending_clear();
            false
        }
        CfgPendingDecision::Cancel => {
            cfg_pending_clear();
            edit(msg, if lang == "ru" {
                "❌ Ввод длинного значения отменён"
            } else {
                "❌ Long value input cancelled"
            })
            .await;
            cfg_redraw_saved_forms(st, &pending.back_data, prefix, lang).await;
            true
        }
        CfgPendingDecision::Capture => {
            let custom_emoji: Vec<(i32, i32, i64)> = msg
                .fmt_entities()
                .map(|list| {
                    list.iter()
                        .filter_map(|e| match e {
                            grammers_tl_types::enums::MessageEntity::CustomEmoji(t) => {
                                Some((t.offset, t.length, t.document_id))
                            }
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let raw = cfg_value_from_message(&text, &custom_emoji);
            match cfg_pending_confirm(&pending, &raw, lang) {
                Ok(confirm) => {
                    cfg_pending_clear();
                    let (was_now, _kb) = fcfg_apply_confirm(&confirm, lang);
                    reload_cfg(st).await;
                    edit(msg, &was_now).await;
                    cfg_redraw_saved_forms(
                        st,
                        &pending.back_data,
                        prefix,
                        lang,
                    )
                    .await;
                    true
                }
                Err(error) => {
                    // Pending stays armed: fix the value and send
                    // again, or cancel.
                    edit(
                        msg,
                        &format!(
                            "{error}\n{}",
                            if lang == "ru" {
                                "Отправь значение ещё раз или «отмена»."
                            } else {
                                "Send the value again or \"cancel\"."
                            }
                        ),
                    )
                    .await;
                    true
                }
            }
        }
    }
}

fn fcfg_register_confirm(confirm: FcfgConfirm) -> String {
    let id = inline::random_hex(8);
    let mut guard = FCFG_CONFIRMS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() > 1024 {
        map.clear();
    }
    map.insert(id.clone(), confirm);
    id
}

fn fcfg_take_confirm(id: &str) -> Option<FcfgConfirm> {
    let taken = FCFG_CONFIRMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .and_then(|m| m.remove(id));
    if taken.is_some() {
        // Tombstone: the cleanup watcher may see the sent article
        // only after chosen consumed the confirm; it must still
        // recognise (and delete) that message.
        let mut guard = FCFG_APPLIED.lock().unwrap_or_else(|e| e.into_inner());
        let map = guard.get_or_insert_with(HashMap::new);
        map.retain(|_, at| at.elapsed() < Duration::from_secs(600));
        map.insert(id.to_string(), Instant::now());
    }
    taken
}

/// Recently applied fcfg confirm ids (cleanup-watcher tombstones).
static FCFG_APPLIED: std::sync::Mutex<Option<HashMap<String, Instant>>> =
    std::sync::Mutex::new(None);

/// inline_temp ids answered by this process: their sent article
/// carries `tg://btn/<temp_id>` and must be deleted on sight,
/// like the original `_inline_btn_target_exists` cache check.
static BTN_TEMP_TARGETS: std::sync::Mutex<Option<HashMap<String, Instant>>> =
    std::sync::Mutex::new(None);

fn btn_remember_temp_target(temp_id: &str) {
    if temp_id.is_empty() {
        return;
    }
    let mut guard = BTN_TEMP_TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() > 1024 {
        map.retain(|_, at| at.elapsed() < Duration::from_secs(3600));
    }
    map.insert(temp_id.to_string(), Instant::now());
}

fn btn_target_exists(st: &State, form_id: &str) -> bool {
    // fcfg confirm articles are our own namespace and promise
    // "This message will be deleted!": pending, already applied
    // (tombstone) or even expired, the article is disposable.
    if form_id.starts_with("fcfg_confirm_") {
        return true;
    }
    if st.inline_shared.forms.get(form_id).is_some() {
        return true;
    }
    BTN_TEMP_TARGETS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|map| map.contains_key(form_id))
}

/// `tg://btn/<id>` targets from TextUrl entities
/// (handlers.py `_extract_btn_form_ids`).
fn extract_btn_form_ids(msg: &Message) -> Vec<String> {
    let entities = match &msg.raw {
        grammers_tl_types::enums::Message::Message(raw) => {
            raw.entities.as_deref().unwrap_or(&[])
        }
        _ => &[],
    };
    btn_form_ids_from_entities(entities)
}

fn btn_form_ids_from_entities(
    entities: &[grammers_tl_types::enums::MessageEntity],
) -> Vec<String> {
    entities
        .iter()
        .filter_map(|e| match e {
            grammers_tl_types::enums::MessageEntity::TextUrl(t) => {
                t.url.strip_prefix(inline::BTN_URL_PREFIX)
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_string)
            }
            _ => None,
        })
        .collect()
}

/// Cleanup decision (handlers.py `mcub_inline_button_cleanup_watcher`):
/// own message, sent via our inline bot, carrying a tg://btn id
/// whose target exists. When the bot id is not known yet, only our
/// own fcfg_confirm_ namespace qualifies.
fn btn_cleanup_should_delete(
    own: bool,
    via_bot_id: Option<i64>,
    bot_id: Option<i64>,
    form_ids: &[String],
    target_exists: impl Fn(&str) -> bool,
) -> bool {
    if !own || form_ids.is_empty() {
        return false;
    }
    match (via_bot_id, bot_id) {
        (Some(via), Some(bot)) if via != bot => return false,
        (None, _) => return false,
        (Some(_), None) => {
            return form_ids.iter().any(|id| id.starts_with("fcfg_confirm_"));
        }
        _ => {}
    }
    form_ids.iter().any(|id| target_exists(id))
}

/// Delete a sent inline-temp/fcfg article ("This message will be
/// deleted!") as soon as the userbot sees it. Without this watcher
/// the article stayed in the chat forever: chosen only edited it
/// when an inline_message_id arrived and the edit succeeded.
fn spawn_btn_cleanup(msg: Message, st: Arc<State>) {
    let form_ids = extract_btn_form_ids(&msg);
    if form_ids.is_empty() {
        return;
    }
    let own = msg.outgoing() || msg.sender_id() == Some(st.me_id);
    let via = msg.via_bot_id();
    tokio::spawn(async move {
        let bot_id = *st.bot_id.lock().await;
        if !btn_cleanup_should_delete(own, via, bot_id, &form_ids, |id| {
            btn_target_exists(&st, id)
        }) {
            return;
        }
        if api_gate("DeleteMessages").is_ok() {
            let _ = msg.delete().await;
        }
    });
}

fn fcfg_confirm_text(confirm_id: &str, is_owner: bool) -> String {
    // config.py fcfg_confirm_article_text, verbatim.
    let tip = if is_owner {
        "\n⏳ <em>This message will be deleted!</em>"
    } else {
        "\n🗿 <em>The message will not be deleted on its own....</em>"
    };
    format!(
        "🎲 <strong><a href='tg://btn/fcfg_confirm_{confirm_id}'>I send a request to the module...\u{200b}</a></strong>{tip}"
    )
}

fn fcfg_current_value(module: Option<&str>, key: &str) -> Option<Json> {
    match module {
        None => read_config_value().get(key).cloned(),
        Some(m) => system::cfg_module_key_value(m, key)
            .and_then(|v| serde_json::from_str(&v.stringify()).ok()),
    }
}

fn fcfg_parse_typed(value_str: &str, current: Option<&Json>) -> Result<Json, String> {
    let current_sys = current.and_then(|v| system::Json::parse(&v.to_string()));
    let parsed = system::parse_typed_value(value_str, current_sys.as_ref())
        .map_err(|_| "validation".to_string())?;
    serde_json::from_str(&parsed.stringify()).map_err(|e| e.to_string())
}

fn fcfg_parse_plain(value_str: &str) -> Json {
    let parsed = system::parse_config_value(&system::strip_formatting(value_str));
    serde_json::from_str(&parsed.stringify()).unwrap_or(Json::Null)
}

/// config.py fcfg_inline_handler: `fcfg set <key_id> <value>`,
/// `fcfg list|dict add|del|set <key_id> [value]`,
/// `fcfg module <module> ...` — articles exactly like the original.
fn fcfg_inline_articles(
    st: &State,
    q: &inline::InlineQueryEvent,
    lang: &str,
) -> Vec<Json> {
    let ru = lang == "ru";
    let query = q.query.trim();
    let usage = || {
        vec![inline::article_result(
            "usage",
            "Usage",
            if ru {
                "Использование: fcfg set <key_id> <value> | fcfg list/dict <add/del/set> <key_id> [value] | fcfg module <module> ..."
            } else {
                "Usage: fcfg set <key_id> <value> | fcfg list/dict <add/del/set> <key_id> [value] | fcfg module <module> ..."
            },
            None,
            Some("HTML"),
            None,
        )]
    };
    let parts: Vec<&str> = query.split_whitespace().collect();
    if parts.len() < 3 {
        return usage();
    }
    // -m/--module are the fcfg command aliases; the inline form
    // must accept them too, not treat "-m" as the action/key.
    let module_mode = parts.len() >= 4
        && (parts[1].eq_ignore_ascii_case("module")
            || parts[1].eq_ignore_ascii_case("-m")
            || parts[1].eq_ignore_ascii_case("--module"));
    if module_mode && parts.len() < 5 {
        return usage();
    }
    let module_name: Option<String> = if module_mode {
        Some(parts[2].to_string())
    } else {
        None
    };
    let action_type = if module_mode { parts[3] } else { parts[1] }.to_lowercase();
    let is_owner = q.from_id == st.ctx.owner_id();
    let article = |confirm: FcfgConfirm, title: String| -> Json {
        let id = fcfg_register_confirm(confirm);
        inline::article_result(
            &id,
            &title,
            &fcfg_confirm_text(&id, is_owner),
            Some(&title),
            Some("HTML"),
            None,
        )
    };
    let error_article = |text: String| -> Vec<Json> {
        vec![inline::article_result(
            "error", "Error", &text, None, Some("HTML"), None,
        )]
    };
    // Resolve key_id (cache) with a legacy direct-key fallback.
    let resolve = |key_id: &str| -> Option<CfgKeyRef> {
        if let Some(found) = cfg_resolve_key_id(key_id) {
            if found.module != module_name {
                return None;
            }
            return Some(found);
        }
        // Old forms carried the raw key name in the switch query.
        let exists = fcfg_current_value(module_name.as_deref(), key_id).is_some();
        if exists {
            return Some(CfgKeyRef {
                module: module_name.clone(),
                key: key_id.to_string(),
                back_data: "cfg_menu".to_string(),
            });
        }
        None
    };
    // Article titles/descriptions carry the value WHOLE: the
    // switch-inline query itself is Telegram-capped at ~256
    // chars, so nothing here needs a smaller artificial cut
    // (the old trunc 30/50 hid what was about to be written).
    // Longer values go through the cfg long-input button.
    match action_type.as_str() {
        "set" => {
            let split: Vec<&str> = if module_mode {
                query.splitn(6, char::is_whitespace).collect()
            } else {
                query.splitn(4, char::is_whitespace).collect()
            };
            let (key_id, value_str) = if module_mode {
                if split.len() < 6 {
                    return error_article("❌ Укажите key_id и значение".into());
                }
                (split[4], split[5])
            } else {
                if split.len() < 4 {
                    return error_article("❌ Укажите key_id и значение".into());
                }
                (split[2], split[3])
            };
            let Some(target) = resolve(key_id) else {
                return error_article(if ru {
                    "❌ ID ключа не найден или истёк".into()
                } else {
                    "❌ Key ID not found or expired".into()
                });
            };
            if target.module.is_none()
                && system::is_protected_config_key(&target.key)
            {
                return vec![inline::article_result(
                    "protected",
                    "Protected",
                    if ru { "❌ Этот ключ защищён" } else { "❌ This key is protected" },
                    None,
                    Some("HTML"),
                    None,
                )];
            }
            let current = fcfg_current_value(target.module.as_deref(), &target.key);
            let value_str = system::strip_formatting(value_str);
            match fcfg_parse_typed(&value_str, current.as_ref()) {
                Ok(value) => {
                    let scope_prefix = match &target.module {
                        Some(m) => format!("[{m}] "),
                        None => String::new(),
                    };
                    let title = format!(
                        "✅ Set: {scope_prefix}{} = {}",
                        target.key,
                        value_str.clone()
                    );
                    vec![article(
                        FcfgConfirm {
                            action: "set".into(),
                            module: target.module.clone(),
                            key: target.key.clone(),
                            value,
                            subkey: None,
                            index: None,
                            back_data: target.back_data.clone(),
                        },
                        title,
                    )]
                }
                Err(e) => error_article(format!("❌ Ошибка: {e}")),
            }
        }
        "list" | "dict" => {
            let kind = action_type.clone();
            let split: Vec<&str> = if module_mode {
                query.splitn(7, char::is_whitespace).collect()
            } else {
                query.splitn(5, char::is_whitespace).collect()
            };
            let (op, key_id, value_str) = if module_mode {
                if split.len() < 6 {
                    return usage();
                }
                (split[4].to_lowercase(), split[5], split.get(6).copied())
            } else {
                if split.len() < 4 {
                    return usage();
                }
                (split[2].to_lowercase(), split[3], split.get(4).copied())
            };
            let Some(target) = resolve(key_id) else {
                return error_article(if ru {
                    "❌ ID ключа не найден или истёк".into()
                } else {
                    "❌ Key ID not found or expired".into()
                });
            };
            if target.module.is_none()
                && system::is_protected_config_key(&target.key)
            {
                return vec![inline::article_result(
                    "protected",
                    "Protected",
                    if ru { "❌ Этот ключ защищён" } else { "❌ This key is protected" },
                    None,
                    Some("HTML"),
                    None,
                )];
            }
            let current = fcfg_current_value(target.module.as_deref(), &target.key)
                .unwrap_or(Json::Null);
            let confirm = |action: &str,
                           value: Json,
                           subkey: Option<String>,
                           index: Option<usize>|
             -> FcfgConfirm {
                FcfgConfirm {
                    action: action.to_string(),
                    module: target.module.clone(),
                    key: target.key.clone(),
                    value,
                    subkey,
                    index,
                    back_data: target.back_data.clone(),
                }
            };
            match (kind.as_str(), op.as_str()) {
                ("list", "add") => {
                    let Some(value_str) = value_str else { return vec![] };
                    let value_str = system::strip_formatting(value_str);
                    let title = if ru {
                        format!("➕ Добавить: {value_str}")
                    } else {
                        format!("➕ Append: {value_str}")
                    };
                    vec![article(
                        confirm("list_add", fcfg_parse_plain(&value_str), None, None),
                        title,
                    )]
                }
                ("dict", "add") => {
                    let Some(value_str) = value_str else { return vec![] };
                    let value_str = system::strip_formatting(value_str);
                    let mut it = value_str.splitn(2, char::is_whitespace);
                    let (Some(subkey), Some(dict_value)) = (it.next(), it.next())
                    else {
                        return error_article(
                            "❌ Укажите ключ и значение: fcfg dict add <key_id> <subkey> <value>"
                                .into(),
                        );
                    };
                    let title = if ru {
                        format!("🔑 Добавить ключ: {subkey} = {dict_value}")
                    } else {
                        format!("🔑 Add key: {subkey} = {dict_value}")
                    };
                    vec![article(
                        confirm(
                            "dict_add",
                            fcfg_parse_plain(dict_value),
                            Some(subkey.to_string()),
                            None,
                        ),
                        title,
                    )]
                }
                ("list", "del") => {
                    let Some(items) = current.as_array() else { return vec![] };
                    if items.is_empty() {
                        return vec![inline::article_result(
                            "empty",
                            "Empty",
                            if ru { "📭 Список пуст" } else { "📭 List is empty" },
                            None,
                            Some("HTML"),
                            None,
                        )];
                    }
                    items
                        .iter()
                        .enumerate()
                        .take(50)
                        .map(|(index, item)| {
                            let shown = item.to_string().trim_matches('"').to_string();
                            let title = if ru {
                                format!("🗑️ Удалить элемент {index}: {shown}")
                            } else {
                                format!("🗑️ Remove element {index}: {shown}")
                            };
                            article(
                                confirm("list_del", Json::Null, None, Some(index)),
                                title,
                            )
                        })
                        .collect()
                }
                ("dict", "del") => {
                    let Some(obj) = current.as_object() else { return vec![] };
                    if obj.is_empty() {
                        return vec![inline::article_result(
                            "empty",
                            "Empty",
                            if ru { "📭 Словарь пуст" } else { "📭 Dictionary is empty" },
                            None,
                            Some("HTML"),
                            None,
                        )];
                    }
                    obj.iter()
                        .take(50)
                        .map(|(subkey, value)| {
                            let title = if ru {
                                format!("🗑️ Удалить ключ: {subkey}")
                            } else {
                                format!("🗑️ Remove key: {subkey}")
                            };
                            let mut result = article(
                                confirm(
                                    "dict_del",
                                    Json::Null,
                                    Some(subkey.clone()),
                                    None,
                                ),
                                title,
                            );
                            result["description"] =
                                json!(format!("Значение: {value}"));
                            result
                        })
                        .collect()
                }
                ("list", "set") => {
                    let Some(value_str) = value_str else { return vec![] };
                    let value_str = system::strip_formatting(value_str);
                    let Some(items) = current.as_array() else { return vec![] };
                    if items.is_empty() {
                        return vec![inline::article_result(
                            "empty",
                            "Empty",
                            if ru { "📭 Список пуст" } else { "📭 List is empty" },
                            None,
                            Some("HTML"),
                            None,
                        )];
                    }
                    items
                        .iter()
                        .enumerate()
                        .take(50)
                        .map(|(index, item)| {
                            let old = item.to_string().trim_matches('"').to_string();
                            let title = if ru {
                                format!(
                                    "✏️ Заменить элемент {index}: {old} → {}",
                                    value_str
                                )
                            } else {
                                format!(
                                    "✏️ Replace element {index}: {old} → {}",
                                    value_str
                                )
                            };
                            article(
                                confirm(
                                    "list_set",
                                    fcfg_parse_plain(&value_str),
                                    None,
                                    Some(index),
                                ),
                                title,
                            )
                        })
                        .collect()
                }
                ("dict", "set") => {
                    let Some(value_str) = value_str else { return vec![] };
                    let value_str = system::strip_formatting(value_str);
                    let Some(obj) = current.as_object() else { return vec![] };
                    if obj.is_empty() {
                        return vec![inline::article_result(
                            "empty",
                            "Empty",
                            if ru { "📭 Словарь пуст" } else { "📭 Dictionary is empty" },
                            None,
                            Some("HTML"),
                            None,
                        )];
                    }
                    obj.iter()
                        .take(50)
                        .map(|(subkey, old_value)| {
                            let old = old_value.to_string().trim_matches('"').to_string();
                            let title = if ru {
                                format!(
                                    "✏️ Установить ключ {subkey}: {old} → {}",
                                    value_str
                                )
                            } else {
                                format!(
                                    "✏️ Set key {subkey}: {old} → {}",
                                    value_str
                                )
                            };
                            article(
                                confirm(
                                    "dict_set",
                                    fcfg_parse_plain(&value_str),
                                    Some(subkey.clone()),
                                    None,
                                ),
                                title,
                            )
                        })
                        .collect()
                }
                _ => vec![],
            }
        }
        _ => vec![],
    }
}

/// Apply a chosen fcfg confirm article (config.py chosen_result_handler):
/// write the value, then show the fcfg_module_update text with 🔙.
fn fcfg_apply_confirm(confirm: &FcfgConfirm, lang: &str) -> (String, inline::InlineKeyboard) {
    let ru = lang == "ru";
    // Defense in depth: a confirm minted before the protected-key
    // rule (or by another path) still cannot write roles/tokens.
    if confirm.module.is_none() && system::is_protected_config_key(&confirm.key) {
        return (
            if ru {
                "❌ Этот ключ защищён".into()
            } else {
                "❌ This key is protected".into()
            },
            inline::InlineKeyboard::new(),
        );
    }
    let mut cfg = read_config_value();
    let old_value = fcfg_current_value(confirm.module.as_deref(), &confirm.key)
        .unwrap_or(Json::Null);
    let mut new_value = old_value.clone();
    match confirm.action.as_str() {
        "set" => new_value = confirm.value.clone(),
        "list_add" => {
            if let Some(items) = new_value.as_array_mut() {
                items.push(confirm.value.clone());
            }
        }
        "list_del" => {
            if let (Some(items), Some(index)) =
                (new_value.as_array_mut(), confirm.index)
            {
                if index < items.len() {
                    items.remove(index);
                }
            }
        }
        "list_set" => {
            if let (Some(items), Some(index)) =
                (new_value.as_array_mut(), confirm.index)
            {
                if index < items.len() {
                    items[index] = confirm.value.clone();
                }
            }
        }
        "dict_add" | "dict_set" => {
            if let (Some(obj), Some(subkey)) =
                (new_value.as_object_mut(), &confirm.subkey)
            {
                obj.insert(subkey.clone(), confirm.value.clone());
            }
        }
        "dict_del" => {
            if let (Some(obj), Some(subkey)) =
                (new_value.as_object_mut(), &confirm.subkey)
            {
                obj.remove(subkey);
            }
        }
        _ => {}
    }
    // tester start_emoji is always stored in href premium form,
    // whichever cfg path wrote it.
    if confirm.module.as_deref() == Some("tester") {
        match confirm.key.as_str() {
            "start_emoji" => {
                if let Some(s) = new_value.as_str() {
                    new_value = json!(system::tester_start_emoji_href(s));
                } else if let Some(n) = new_value.as_u64() {
                    new_value = json!(system::tester_start_emoji_href(&n.to_string()));
                }
            }
            "start_emoji_dynamically" => {
                if matches!(confirm.action.as_str(), "dict_add" | "dict_set") {
                    if let Some(sub) = &confirm.subkey {
                        if matches!(sub.as_str(), "low_emoji" | "high_emoji") {
                            if let Some(s) = new_value.get(sub).and_then(|v| v.as_str()) {
                                let href = system::tester_start_emoji_href(s);
                                new_value[sub] = json!(href);
                            }
                        }
                    }
                } else if let Some(s) = new_value.as_str() {
                    new_value = json!(system::tester_dynamic_emojis_href(s));
                } else if let Some(obj) = new_value.as_object_mut() {
                    for key in ["low_emoji", "high_emoji"] {
                        if let Some(s) = obj.get(key).and_then(|v| v.as_str()) {
                            let href = system::tester_start_emoji_href(s);
                            obj.insert(key.into(), json!(href));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    match &confirm.module {
        None => {
            cfg[&confirm.key] = new_value.clone();
        }
        Some(module) => {
            if cfg.get("module_configs").is_none() {
                cfg["module_configs"] = json!({});
            }
            if cfg["module_configs"].get(module).is_none() {
                cfg["module_configs"][module] = json!({});
            }
            cfg["module_configs"][module][&confirm.key] = new_value.clone();
        }
    }
    write_config_value(&cfg);
    // Was/now shows both values WHOLE (the old take(40) cut a
    // long info_custom_text to a stub). If was+now together
    // exceed Telegram's 4096-char message limit, the sending
    // layer falls back to a truncated render -- config.json
    // still holds the full value either way.
    let display = |value: &Json| -> String {
        let text = match value {
            Json::String(s) => s.clone(),
            other => other.to_string(),
        };
        esc(&text)
    };
    let quote = if display(&old_value).chars().count()
        + display(&new_value).chars().count() > 300
    {
        "blockquote expandable"
    } else {
        "blockquote"
    };
    let scope_label = confirm.module.as_deref().unwrap_or("kernel");
    let text = if ru {
        format!(
            "{} Ключ <code>{}</code> модуля <code>{}</code> <b>обновлён!</b>\n<{quote}><i>Было: {}</i>\n<b>Стало:</b> <code>{}</code></blockquote>",
            tg("5238156910363950406", "✏️"),
            esc(&confirm.key),
            esc(scope_label),
            display(&old_value),
            display(&new_value),
        )
    } else {
        format!(
            "✏️ Key <code>{}</code> of module <code>{}</code> <b>updated!</b>\n<{quote}><i>Was: {}</i>\n<b>Now:</b> <code>{}</code></blockquote>",
            esc(&confirm.key),
            esc(scope_label),
            display(&old_value),
            display(&new_value),
        )
    };
    let kb = inline::InlineKeyboard::new().row(vec![
        inline::InlineButton::callback("🔙", confirm.back_data.clone()),
    ]);
    (text, kb)
}

/// The cfg form for a just-applied fcfg confirm, rendered AFTER the
/// write: cfg_screen re-reads config.json (kernel keys, module
/// stored values over schema defaults -- the live config, like
/// config.py update_live_config_schema + show_*_key_view), so the
/// form shows the new value immediately instead of after the user
/// presses 🔙 / re-enters the key. None only when the back screen
/// no longer resolves (indices shifted), caller then keeps the
/// Was/Now text with its 🔙 button.
fn fcfg_refreshed_form(
    confirm: &FcfgConfirm,
    prefix: &str,
    lang: &str,
) -> Option<(String, inline::InlineKeyboard, bool)> {
    cfg_screen(&confirm.back_data, prefix, lang)
}

/// Edit one inline message to a cfg screen, rich-aware exactly
/// like the cfg callback edit (rich key views via MTProto, plain
/// Bot API fallback with the rich HTML flattened).
async fn cfg_edit_inline_message(
    bot: &inline::BotApiClient,
    st: &Arc<State>,
    inline_id: &str,
    text: &str,
    kb: &inline::InlineKeyboard,
    rich: bool,
) {
    if rich && rich_edit_inline_kb(st, inline_id, text, kb).await {
        return;
    }
    let plain = if rich {
        inline::parse_rich_form(text).text_html
    } else {
        text.to_string()
    };
    let target = inline::EditTarget::InlineMessage(inline_id.to_string());
    if bot
        .edit_message_text(&target, &plain, Some("HTML"), Some(kb))
        .await
        .is_err()
        && plain.chars().count() > 4000
    {
        // Telegram 4096 fallback render only; stored value whole.
        let _ = bot
            .edit_message_text(
                &target,
                &loader::truncate_html(&plain, 4000),
                Some("HTML"),
                Some(kb),
            )
            .await;
    }
}

/// Switch-inline system heads: config writes (fcfg), terminal stdin,
/// module catalog/install, language install. Privileged
/// (owner/sudo/admin) ONLY -- a narrow inline grant (`inline:*`,
/// `inline:fcfg`, sec "Inline" category) must never reach them
/// (audit_full/15 #2). Checked on the query AND on the chosen
/// result, since chosen is where the write/shell input happens.
const SWITCH_SYSTEM_HEADS: &[&str] = &[
    "fcfg", "term_stdin", "term_next", "catalog_search",
    "catalog_install_input", "lang_install",
];

fn switch_system_head(query: &str) -> bool {
    let head = query.split_whitespace().next().unwrap_or("");
    SWITCH_SYSTEM_HEADS.contains(&head) || head.starts_with("fcfg")
}

async fn switch_privileged(st: &State, from_id: i64) -> bool {
    let (role, _, _, _) = st.role_and_rules(from_id).await;
    matches!(role.as_str(), "owner" | "sudo" | "admin")
}

/// Switch-inline queries behind system buttons. Returns true when the
/// query was answered here. System heads re-check privilege here, so
/// no caller-side grant can widen them.
async fn handle_switch_query(
    bot: &inline::BotApiClient,
    st: &Arc<State>,
    q: &inline::InlineQueryEvent,
    lang: &str,
) -> bool {
    let ru = lang == "ru";
    if switch_system_head(&q.query) && !switch_privileged(st, q.from_id).await {
        let denial = inline::article_result(
            "denied",
            if ru { "🚫 Нет доступа" } else { "🚫 No access" },
            if ru { "🚫 <b>Нет доступа</b>" } else { "🚫 <b>No access</b>" },
            None, Some("HTML"), None,
        );
        let _ = bot.answer_inline_query(&q.id, vec![denial], 0, true, None).await;
        return true;
    }
    if q.query.trim_start().starts_with("fcfg") {
        let results = fcfg_inline_articles(st, q, lang);
        let _ = bot.answer_inline_query(&q.id, results, 0, true, None).await;
        return true;
    }
    let mut parts = q.query.splitn(2, char::is_whitespace);
    let head = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("").trim_start();
    let article = |id: &str, title: String, text: String| {
        inline::article_result(id, &title, &text, None, Some("HTML"), None)
    };
    let result = match head {
        "term_stdin" | "term_next" => {
            let mut it = rest.splitn(3, char::is_whitespace);
            let _chat = it.next().unwrap_or("");
            let _hex = it.next().unwrap_or("");
            let typed = it.next().unwrap_or("").trim();
            let title = if head == "term_stdin" {
                if typed.is_empty() {
                    if ru { "✏️ stdin: введи текст".into() }
                    else { "✏️ stdin: type text".into() }
                } else {
                    format!("✏️ stdin ← {typed}")
                }
            } else if typed.is_empty() {
                if ru { "⏭ след. команда: введи команду".into() }
                else { "⏭ next command: type a command".into() }
            } else {
                format!("⏭ {typed}")
            };
            article(head, title,
                format!("<code>{}</code>", esc(if typed.is_empty() { "…" } else { typed })))
        }
        "catalog_search" => {
            let mut it = rest.splitn(2, char::is_whitespace);
            let _repo = it.next().unwrap_or("all");
            let typed = it.next().unwrap_or("").trim();
            let title = if typed.is_empty() {
                if ru { "🔎 Найти модуль: введи запрос".into() }
                else { "🔎 Search module: type a query".into() }
            } else {
                format!("🔎 {typed}")
            };
            article("catalog_search", title,
                format!("🔎 <code>{}</code>", esc(typed)))
        }
        "lang_install" => {
            let typed = rest.trim();
            let title = if ru { "➕ Установить язык по URL" } else { "➕ Install language from URL" };
            article("lang_install", title.to_string(),
                format!("➕ <code>{}</code>", esc(typed)))
        }
        _ => return false,
    };
    let _ = st;
    let _ = bot.answer_inline_query(&q.id, vec![result], 0, true, None).await;
    true
}

/// Chosen results of the switch-inline buttons above.
async fn handle_switch_chosen(
    bot: &inline::BotApiClient,
    st: &Arc<State>,
    chosen: &inline::ChosenResultEvent,
    prefix: &str,
    lang: &str,
) -> bool {
    let ru = lang == "ru";
    let head = chosen.result_id.as_str();
    // Chosen is the executing step (fcfg write, terminal stdin,
    // catalog install): re-check privilege before consuming any
    // confirm token, whatever the query step allowed.
    if (switch_system_head(&chosen.query)
        || SWITCH_SYSTEM_HEADS.contains(&head))
        && !switch_privileged(st, chosen.from_id).await
    {
        return true;
    }
    if chosen.query.trim_start().starts_with("fcfg") {
        if let Some(confirm) = fcfg_take_confirm(head) {
            let (text, _kb) = fcfg_apply_confirm(&confirm, lang);
            reload_cfg(st).await;
            // Redraw the form from the live config right away:
            // the chosen message becomes the key view with the
            // new value (no 🔙 re-entry), and the saved cfg form
            // message the Edit button came from -- a different
            // message, tracked like config.py msg_manager -- is
            // edited to the same fresh screen, so neither keeps
            // showing the old value.
            let saved_ids = cfg_saved_form_messages(&confirm.back_data);
            match fcfg_refreshed_form(&confirm, prefix, lang) {
                Some((form_text, form_kb, rich)) if !saved_ids.is_empty() => {
                    // The saved cfg form is redrawn in place with
                    // the new value. The chosen article itself is
                    // NOT turned into a second form: it carries
                    // "This message will be deleted!" and the
                    // cleanup watcher deletes it on sight.
                    for saved_id in &saved_ids {
                        if Some(saved_id) != chosen.inline_message_id.as_ref() {
                            cfg_edit_inline_message(
                                bot, st, saved_id, &form_text, &form_kb,
                                rich,
                            ).await;
                        }
                    }
                }
                _ => {
                    // No saved form to redraw (manual fcfg query):
                    // confirmation goes to the owner's bot PM, like
                    // the original chosen_result_handler, and the
                    // article message is deleted by the watcher.
                    if bot.send_message(
                        st.owner_id(), &text, Some("HTML"), None,
                    ).await.is_err() && text.chars().count() > 4000 {
                        // Telegram 4096 fallback render only.
                        let _ = bot.send_message(
                            st.owner_id(),
                            &loader::truncate_html(&text, 4000),
                            Some("HTML"), None,
                        ).await;
                    }
                }
            }
            return true;
        }
        // Legacy article (result id "fcfg"): fall through to old path.
        if head != "fcfg" {
            return true;
        }
    }
    if !matches!(head, "term_stdin" | "term_next" | "fcfg"
        | "catalog_search" | "catalog_install_input" | "lang_install")
    {
        return false;
    }
    let edit_chosen = |text: String, kb: inline::InlineKeyboard| {
        let bot = bot.clone();
        let inline_id = chosen.inline_message_id.clone();
        async move {
            if let Some(id) = inline_id {
                let _ = bot.edit_message_text(
                    &inline::EditTarget::InlineMessage(id),
                    &text, Some("HTML"), Some(&kb),
                ).await;
            }
        }
    };
    let rest = chosen.query.splitn(2, char::is_whitespace)
        .nth(1).unwrap_or("").trim_start().to_string();
    match head {
        "term_stdin" | "term_next" => {
            let mut it = rest.splitn(3, char::is_whitespace);
            let chat_id: i64 = it.next().unwrap_or("").parse().unwrap_or(0);
            let hex = it.next().unwrap_or("").to_string();
            let typed = it.next().unwrap_or("").trim().to_string();
            let slot_name = term_unhex(&hex).unwrap_or_else(|| "1".into());
            if head == "term_stdin" {
                let slots = st.term_slots.lock().await;
                match slots.get(&(chat_id, slot_name.clone())) {
                    Some(slot) if !*slot.done.lock().unwrap() => {
                        let _ = slot.stdin_tx.send(typed.clone());
                        drop(slots);
                        edit_chosen(format!("☑️ stdin{} ← <code>{}</code>",
                            if slot_name == "1" { String::new() }
                            else { format!(" @{slot_name}") },
                            esc(&typed)), inline::InlineKeyboard::new()).await;
                    }
                    _ => {
                        edit_chosen(format!("{} <i>{}</i>",
                            tg("5465132703458270101", "🗯"),
                            system::term_str(lang, "no_running_commands")),
                            inline::InlineKeyboard::new()).await;
                    }
                }
            } else {
                if typed.is_empty() {
                    edit_chosen(format!("{} <i>{}</i>",
                        tg("5465132703458270101", "🗯"),
                        system::term_str(lang, "command_not_specified")),
                        inline::InlineKeyboard::new()).await;
                    return true;
                }
                let background_enabled = term_config().get("background")
                    .and_then(Json::as_bool).unwrap_or(false);
                let (_slot, background, quiet, cmd) =
                    parse_term_args(&typed, background_enabled);
                {
                    let slots = st.term_slots.lock().await;
                    if let Some(existing) = slots.get(&(chat_id, slot_name.clone())) {
                        if !*existing.done.lock().unwrap() {
                            let slot_label = if slot_name != "1" {
                                format!(" (@{})", esc(&slot_name))
                            } else { String::new() };
                            edit_chosen(format!("{} <i>{}{slot_label}</i>",
                                tg("5465132703458270101", "🗯"),
                                system::term_str(lang, "command_already_running")),
                                inline::InlineKeyboard::new()).await;
                            return true;
                        }
                    }
                }
                match term_spawn(st, chat_id, &slot_name, &cmd, quiet, background, lang).await {
                    Ok(slot) => {
                        if let Some(inline_id) = chosen.inline_message_id.clone() {
                            if slot.cfg.rich_mode {
                                *slot.target.lock().await =
                                    Some(TermTarget::RichForm { inline_id });
                            } else if let Some(token) =
                                st.cfg.lock().await.inline_bot_token.clone()
                            {
                                *slot.target.lock().await =
                                    Some(TermTarget::Form { token, inline_id });
                            }
                        }
                        term_edit(st, &slot, lang).await;
                    }
                    Err(e) => {
                        edit_chosen(format!("{} <i>{}</i> <code>{}</code>",
                            tg("5465132703458270101", "🗯"),
                            system::term_str(lang, "launch_error"),
                            esc(&e)), inline::InlineKeyboard::new()).await;
                    }
                }
            }
        }
        "fcfg" => {
            let text = system::handle_system("fcfg", &rest, prefix, lang)
                .unwrap_or_else(|| if ru {
                    "⚠️ Не удалось применить".into()
                } else { "⚠️ Failed to apply".into() });
            reload_cfg(st).await;
            edit_chosen(text, inline::InlineKeyboard::new()).await;
        }
        "catalog_search" => {
            let mut it = rest.splitn(2, char::is_whitespace);
            let repo_arg = it.next().unwrap_or("all").to_string();
            let typed = it.next().unwrap_or("").trim().to_string();
            let repos = dlm_repos(st);
            let selected: Vec<String> = repos.iter().enumerate()
                .filter(|(i, _)| repo_arg == "all"
                    || repo_arg.parse::<usize>().ok() == Some(*i))
                .map(|(_, r)| r.clone()).collect();
            let lists = dlm_all_repo_modules(st, &selected).await;
            let mut results: Vec<(String, String)> = Vec::new();
            for (repo, (_, modules)) in selected.iter().zip(lists) {
                for name in modules {
                    if typed.is_empty()
                        || name.to_lowercase()
                            .contains(&typed.to_lowercase())
                    {
                        results.push((repo.clone(), name));
                    }
                }
            }
            let pending_id = inline::random_hex(6);
            dlm_pending_insert(st, pending_id.clone(), DlmPending {
                kind: "search".into(),
                query: typed,
                results,
                send_only: false,
                chat_id: 0,
                created: Instant::now(),
            }).await;
            match catalog_search_screen(st, &pending_id, 1, lang).await {
                Some((text, kb)) => edit_chosen(text, kb).await,
                None => edit_chosen(loader::loader_str(
                    lang, "catalog_search_expired", &[]),
                    inline::InlineKeyboard::new()).await,
            }
        }
        "lang_install" => {
            // translations.py _download_language: http(s) .yaml/.yml,
            // <=2MiB, UTF-8 mapping, saved to core/langpacks/custom/.
            let url = rest.trim().to_string();
            let result: Result<(String, String), String> = async {
                if !url.starts_with("https://") {
                    return Err("only HTTPS URLs are supported".into());
                }
                let file = url.split(['?', '#']).next().unwrap_or("")
                    .rsplit('/').next().unwrap_or("").to_string();
                let locale = file.strip_suffix(".yaml")
                    .or_else(|| file.strip_suffix(".yml"))
                    .map(|s| s.to_ascii_lowercase())
                    .filter(|s| !s.is_empty() && s.len() <= 64
                        && !s.contains("..")
                        && s.chars().all(|c| c.is_ascii_alphanumeric()
                            || matches!(c, '_' | '.' | '-')))
                    .ok_or("URL must point to a .yaml or .yml file")?;
                let mut opts = crate::fetch::FetchOpts::new(2 * 1024 * 1024, 30);
                opts.user_agent = Some("MCUB-langpack-installer/1.1".into());
                let bytes = crate::fetch::fetch_bytes_async(url.clone(), opts).await?;
                let text = String::from_utf8(bytes)
                    .map_err(|_| "language pack must be UTF-8".to_string())?;
                if !text.lines().any(|l| !l.starts_with(char::is_whitespace)
                    && l.trim_end().ends_with(':'))
                {
                    return Err("YAML root must be a non-empty mapping".into());
                }
                let dir = std::path::Path::new("core/langpacks/custom");
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                let target = dir.join(format!("{locale}.yaml"));
                std::fs::write(&target, text).map_err(|e| e.to_string())?;
                Ok((locale, target.to_string_lossy().to_string()))
            }.await;
            match result {
                Ok((locale, path)) => {
                    let kb = inline::InlineKeyboard::new()
                        .row(vec![inline::InlineButton::callback(
                            if ru { format!("✅ Использовать {locale}") }
                            else { format!("✅ Use {locale}") },
                            format!("lang_set_{locale}"))
                            .with_style(inline::ButtonStyle::Success)])
                        .row(vec![
                            inline::InlineButton::callback(
                                if ru { "🌐 Другие языки" } else { "🌐 Other languages" },
                                "lang_other").with_style(inline::ButtonStyle::Primary),
                            inline::InlineButton::callback(
                                if ru { "🔙 Основные языки" } else { "🔙 Main languages" },
                                "lang_main").with_style(inline::ButtonStyle::Primary),
                        ]);
                    edit_chosen(if ru {
                        format!("✅ Язык <code>{}</code> установлен: <code>{}</code>",
                            esc(&locale), esc(&path))
                    } else {
                        format!("✅ Language <code>{}</code> installed: <code>{}</code>",
                            esc(&locale), esc(&path))
                    }, kb).await;
                }
                Err(e) => {
                    let (_text, kb) = setlang_screen("lang_other", lang);
                    edit_chosen(if ru {
                        format!("❌ Не удалось установить языковой пакет: <code>{}</code>",
                            esc(&e.chars().take(300).collect::<String>()))
                    } else {
                        format!("❌ Failed to install language pack: <code>{}</code>",
                            esc(&e.chars().take(300).collect::<String>()))
                    }, kb).await;
                }
            }
            return true;
        }
        "catalog_install_input" => {
            let typed = rest.trim().to_string();
            let lower_typed = typed.to_lowercase();
            if lower_typed.starts_with("https://")
                || lower_typed.starts_with("http://")
            {
                let stem = loader::stem_from_url(&typed);
                let outcome = dlm_install_url(st, &typed, &stem, prefix,
                                              lang, None).await;
                edit_chosen(loader::truncate_html(&outcome.text, 4000),
                            inline::InlineKeyboard::new()).await;
                return true;
            }
            let name = strip_py_suffix(&typed);
            if !loader::valid_stem(&name) {
                edit_chosen(loader::loader_str(
                    lang, "module_not_found_repos",
                    &[("module_name", &name)]),
                    inline::InlineKeyboard::new()).await;
                return true;
            }
            let repos = dlm_repos(st);
            let lists = dlm_all_repo_modules(st, &repos).await;
            let mut matches: Vec<(String, String)> = Vec::new();
            for (repo, (_, modules)) in repos.iter().zip(&lists) {
                if let Some(found) = modules.iter()
                    .find(|m| m.eq_ignore_ascii_case(&name))
                {
                    matches.push((repo.clone(), found.clone()));
                }
            }
            if matches.len() > 1 {
                let pending_id = inline::random_hex(6);
                dlm_pending_insert(st, pending_id.clone(), DlmPending {
                    kind: "choice".into(),
                    query: name.clone(),
                    results: matches.clone(),
                    send_only: false,
                    chat_id: 0,
                    created: Instant::now(),
                }).await;
                let mut rows: Vec<Vec<(String, String, String)>> = Vec::new();
                for (idx, (repo, _)) in matches.iter().enumerate() {
                    let repo_idx = repos.iter().position(|r| r == repo)
                        .unwrap_or(0);
                    let (repo_name, _) = dlm_repo_modules(st, repo).await;
                    let label: String = repo_name.chars().take(40).collect();
                    rows.push(vec![btn(
                        &format!("{}. {label}", repo_idx + 1),
                        &format!("dlm_pick_{pending_id}_{idx}"), "")]);
                }
                rows.push(vec![btn(
                    &loader::loader_str(lang, "dlm_repo_choice_cancel", &[]),
                    &format!("dlm_cancel_{pending_id}"), "")]);
                let action = loader::loader_str(
                    lang, "dlm_repo_choice_action_install", &[]);
                edit_chosen(loader::loader_str(
                    lang, "dlm_repo_choice_title", &[
                        ("module_name", &name), ("action", &action),
                    ]), kb_rows(rows)).await;
            } else if let Some((repo, canonical)) = matches.first() {
                let url = format!("{repo}/{canonical}.py");
                let outcome = dlm_install_url(st, &url, canonical, prefix,
                                              lang, None).await;
                edit_chosen(loader::truncate_html(&outcome.text, 4000),
                            inline::InlineKeyboard::new()).await;
            } else {
                let mut done = false;
                for repo in &repos {
                    let url = format!("{repo}/{name}.py");
                    if let Ok(result) = loader::fetch_https(
                        &url, loader::MAX_MODULE_BYTES, 15).await
                    {
                        let mut log = loader::InstallLog::new(lang);
                        log.add_key("log_start", &[
                            ("action", "ycтaнoвкy"),
                            ("module_name", &name),
                        ]);
                        let outcome = dlm_install_fetched(
                            st, &url, &name, &result.body, prefix, lang,
                            &mut log, None).await;
                        edit_chosen(loader::truncate_html(
                            &outcome.text, 4000),
                            inline::InlineKeyboard::new()).await;
                        done = true;
                        break;
                    }
                }
                if !done {
                    edit_chosen(loader::loader_str(
                        lang, "module_not_found_repos",
                        &[("module_name", &name)]),
                        inline::InlineKeyboard::new()).await;
                }
            }
        }
        _ => unreachable!(),
    }
    true
}


/// Answer inline-handler outputs over MTProto as the bot when at
/// least one is a rich article. Media articles are not supported on
/// this path (caller falls back to Bot API for the whole list).
async fn answer_rich_inline_outputs(
    st: &Arc<State>,
    query_id: &str,
    outputs: &[pymodules::PyOutput],
    rich_of: &(dyn Fn(&pymodules::PyOutput) -> Option<Json> + Sync),
) -> Result<(), String> {
    let client = inline::mtproto_bot_client()
        .ok_or("MTProto inline bot client is not running")?;
    let query_id: i64 = query_id.trim().parse()
        .map_err(|_| format!("inline query id {query_id:?} is not numeric"))?;
    let mut results = Vec::new();
    for (i, output) in outputs.iter().take(50).enumerate() {
        let article = output.form.get("article").cloned().unwrap_or(Json::Null);
        if article.get("media_url").and_then(Json::as_str).is_some()
            || article.get("photo_url").and_then(Json::as_str).is_some()
        {
            return Err("media article in rich inline list".into());
        }
        let result_id = output.form.get("temp_id").and_then(Json::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("py_{i}"));
        let title = article.get("title").and_then(Json::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| output.text.chars().take(64).collect());
        let description = article.get("description").and_then(Json::as_str)
            .map(str::to_string);
        let markup = py_keyboard(&output.buttons).to_reply_markup();
        if let Some(rich) = rich_of(output) {
            let action = json!({"rich": rich});
            // Files must be uploaded by the bot account answering.
            let files = inline::rich_files_from_payload(
                &client,
                action["rich"].get("files").unwrap_or(&Json::Null),
            ).await.map_err(|e| e.to_string())?;
            let html = payload_str(&rich, "rich_html")
                .or_else(|| payload_str(&rich, "rich_blocks_html"));
            let built = inline::build_input_rich_message(
                html,
                payload_str(&rich, "rich_markdown"),
                None,
                &files,
                inline::RichOptions {
                    rtl: rich.get("rtl").and_then(Json::as_bool).unwrap_or(false),
                    noautolink: rich.get("noautolink")
                        .and_then(Json::as_bool).unwrap_or(false),
                },
            ).map_err(|e| e.to_string())?;
            results.push(inline::rich_inline_result(
                &result_id, Some(&title), description.as_deref(), built, markup,
            ).map_err(|e| e.to_string())?);
        } else {
            let text_html = article.get("text").and_then(Json::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| output.html.clone());
            let (text, entities) = grammers_client::parsers::parse_html_message(
                &preprocess_premium_html(&inline::rich_html_to_plain_html(&text_html)));
            results.push(inline::plain_inline_result(
                &result_id, Some(&title), description.as_deref(),
                text, entities, markup,
            ));
        }
    }
    let _ = st;
    api_gate("SetInlineBotResults")?;
    inline::mtproto_set_inline_bot_results(
        &client, query_id, results, 0, true, None, None,
    ).await.map(|_| ()).map_err(|e| e.to_string())
}

/// Throttle for suppressed inline transport errors: first, then
/// every 30th (409 retries run ~1/s, so roughly every 30 s).
fn inline_error_log_due(count: u64) -> bool {
    count == 5 || (count > 5 && count % 30 == 0)
}

/// Empty inline query (@bot with nothing): the rich man list as a
/// rich inline result with pagination buttons, answered over
/// MTProto as the bot. The old answer was a Bot API article with
/// the plain blockquote conversion of the rich list.
async fn answer_empty_inline_man(
    st: &Arc<State>,
    query_id: &str,
    prefix: &str,
    lang: &str,
) -> Result<(), String> {
    sync_man_meta(st);
    let client = inline::mtproto_bot_client()
        .ok_or("MTProto inline bot client is not running")?;
    let query_id: i64 = query_id.trim().parse()
        .map_err(|_| format!("inline query id {query_id:?} is not numeric"))?;
    let rich_html = system::man_rich_html("", prefix, lang, 0);
    let built = inline::build_input_rich_message(
        Some(&rich_html), None, None, &[],
        inline::RichOptions::default(),
    ).map_err(|e| e.to_string())?;
    let markup = py_keyboard(&system_buttons(system::man_buttons(0, lang)))
        .to_reply_markup();
    let result = inline::rich_inline_result(
        "menu", Some("MCUB"), None, built, markup,
    ).map_err(|e| e.to_string())?;
    api_gate("SetInlineBotResults")?;
    inline::mtproto_set_inline_bot_results(
        &client, query_id, vec![result], 0, true, None, None,
    ).await.map(|_| ()).map_err(|e| e.to_string())
}

async fn handle_inline_event(token: &str, st: &Arc<State>, ev: inline::InlineEvent) {
    let bot = inline::BotApiClient::new(token.to_string());
    let (prefix, lang) = {
        let c = st.cfg.lock().await;
        (c.command_prefix.clone(), c.language.clone())
    };
    let ru = lang == "ru";
    match ev {
        inline::InlineEvent::Ready { bot_id, username } => {
            *st.bot_id.lock().await = Some(bot_id);
            if username.is_some() {
                *st.ctx.bot_username.lock().await = username;
            }
        }
        inline::InlineEvent::Error(e) => {
            // Transport noise (TLS EOF, 409 other poller) is not
            // terminal material in the original — but suppressing it
            // entirely hid a dead poller after restart behind a
            // quiet log. Log the first and every 30th repeat.
            if e.contains("curl") || e.contains("409") || e.contains("Conflict") {
                static SUPPRESSED: std::sync::atomic::AtomicU64 =
                    std::sync::atomic::AtomicU64::new(0);
                let n = SUPPRESSED
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    + 1;
                if inline_error_log_due(n) {
                    eprintln!(" [inline] {e} (transport error x{n})");
                }
            } else {
                eprintln!(" [inline] {e}");
            }
        }
        inline::InlineEvent::ChosenInlineResult(chosen) => {
            // Shared polling already recorded inline_message_id on the
            // form and woke its waiters; now the module chosen handler.

            if handle_switch_chosen(&bot, st, &chosen, &prefix, &lang).await {
                return;
            }
            if let Some(py) = &st.py {
                let (temp_id, typed) = split_chosen_query(&chosen.query, &chosen.result_id);
                let form = st.inline_shared.forms.get(&chosen.result_id)
                    .or_else(|| st.inline_shared.forms.get(&temp_id));
                let chat_id = form.as_ref().and_then(|f| f.chat_id).unwrap_or(0);
                let message_id = form.as_ref().and_then(|f| f.message_id).unwrap_or(0);
                let outputs = py.chosen(chat_id, chosen.from_id, message_id, json!({
                    "temp_id": temp_id,
                    "query": chosen.query,
                    "typed_text": typed,
                    "inline_message_id": chosen.inline_message_id,
                    "result_id": chosen.result_id,
                })).await;
                render_chosen_outputs(st, chosen.inline_message_id.as_deref(), outputs).await;
            }
        }
        inline::InlineEvent::CallbackDenied(cb) => {
            let _ = cb;
        }
        inline::InlineEvent::Message(message) => {
            let _ = message;
        }
        inline::InlineEvent::BotCommand(cmd) => {
            let from = cmd.from_id().unwrap_or(0);
            let chat_id = cmd.chat_id();
            let (role, rules, _, _) = st.role_and_rules(from).await;
            match cmd.command.as_str() {
                "start" => {
                    let text = if ru {
                        format!("<b>{} Привет! Я бот от MCUB-fork</b>\nРазработчики:\n<blockquote>fork: @Hairpin00\nОригинал: @Mitrichq</blockquote>",
                            tg("6012620675829734836", "❤️"))
                    } else {
                        format!("<b>{} Hello! I am a bot from MCUB-fork</b>\nDevelopers:\n<blockquote>fork: @Hairpin00\nOriginal: @Mitrichq</blockquote>",
                            tg("6012620675829734836", "❤️"))
                    };
                    let kb = inline::InlineKeyboard::new()
                        .row(vec![
                            inline::InlineButton::url(
                                if ru { "Репозиторий" } else { "Repository" },
                                "https://github.com/hairpin01/MCUB-fork"),
                            inline::InlineButton::url(
                                if ru { "Оригинальный MCUBFB" } else { "Original MCUBFB" },
                                "https://github.com/Mitrichdfklwhcluio/MCUBFB"),
                        ])
                        .row(vec![inline::InlineButton::url(
                            if ru { "Поддержка" } else { "Support" },
                            "https://t.me/+LVnbdp4DNVE5YTFi")]);
                    // Original replies with the ZXNS.mp4 video; fall back
                    // to a plain message when the video send fails.
                    let video = bot.call("sendVideo", json!({
                        "chat_id": chat_id,
                        "video": "https://x0.at/ZXNS.mp4",
                        "caption": text,
                        "parse_mode": "HTML",
                        "reply_markup": kb.to_json(),
                    })).await;
                    if video.is_err() {
                        let _ = bot.send_message(chat_id, &text, Some("HTML"), Some(&kb)).await;
                    }
                }
                "profile" => {
                    // command.py: first+last name, profile photo as
                    // the message file, caption = profile text.
                    let mut name = cmd.message.from_username.clone()
                        .map(|u| format!("@{u}")).unwrap_or_default();
                    if from != 0 {
                        if let Ok(chat) = bot.call("getChat",
                            json!({"chat_id": from})).await
                        {
                            let first = chat.get("first_name")
                                .and_then(Json::as_str).unwrap_or("");
                            let last = chat.get("last_name")
                                .and_then(Json::as_str).unwrap_or("");
                            if !first.is_empty() || !last.is_empty() {
                                name = format!("{first} {last}").trim().to_string();
                            }
                        }
                    }
                    let text = if ru {
                        format!("<b>Профиль:</b>\n<b>Имя:</b> {}\n<b>Префикс:</b> <code>{}</code>\n<b>Версия ядра:</b> {VERSION}",
                            esc(&name), esc(&prefix))
                    } else {
                        format!("<b>Profile:</b>\n<b>Name:</b> {}\n<b>Prefix:</b> <code>{}</code>\n<b>Kernel version:</b> {VERSION}",
                            esc(&name), esc(&prefix))
                    };
                    let kb = inline::InlineKeyboard::new().row(vec![
                        inline::InlineButton::url(
                            if ru { "Репозиторий" } else { "Repository" },
                            "https://github.com/hairpin01/MCUB-fork"),
                    ]);
                    let mut sent = false;
                    if from != 0 {
                        if let Ok(photos) = bot.call("getUserProfilePhotos",
                            json!({"user_id": from, "limit": 1})).await
                        {
                            let file_id = photos.get("photos")
                                .and_then(Json::as_array)
                                .and_then(|p| p.first())
                                .and_then(Json::as_array)
                                .and_then(|sizes| sizes.last())
                                .and_then(|s| s.get("file_id"))
                                .and_then(Json::as_str)
                                .map(str::to_string);
                            if let Some(file_id) = file_id {
                                sent = bot.call("sendPhoto", json!({
                                    "chat_id": chat_id, "photo": file_id,
                                    "caption": text, "parse_mode": "HTML",
                                    "reply_markup": kb.to_json(),
                                })).await.is_ok();
                            }
                        }
                    }
                    if !sent {
                        let _ = bot.send_message(chat_id, &text, Some("HTML"), Some(&kb)).await;
                    }
                }
                "ping" => {
                    let _ = bot.send_message(chat_id,
                        &format!("<blockquote>{} Pong!</blockquote>",
                            tg("6010179991944305029", "☺️")),
                        Some("HTML"), None).await;
                }
                "init" => {
                    // Owner-only, private chat only; silent otherwise.
                    if role != "owner" || chat_id <= 0 {
                        return;
                    }
                    let _ = bot.call("sendVideo", json!({
                        "chat_id": chat_id, "video": "https://x0.at/Y4ie.mp4",
                    })).await;
                    let kb = inline::InlineKeyboard::new().row(vec![
                        inline::InlineButton::callback("RU", "start_lang_ru")
                            .with_style(inline::ButtonStyle::Primary),
                        inline::InlineButton::callback("EN", "start_lang_en")
                            .with_style(inline::ButtonStyle::Primary),
                    ]);
                    let text = format!("{} {}",
                        tg("6010399722471168034", "❔"),
                        if ru { "Выберите язык" } else { "Choose a language" });
                    let _ = bot.send_message(chat_id, &text, Some("HTML"), Some(&kb)).await;
                }
                "delete_mcub_bot" => {
                    // Group/channel + admin/sudo/owner only.
                    if chat_id >= 0 || !matches!(role.as_str(), "owner" | "sudo" | "admin") {
                        return;
                    }
                    let _ = rules;
                    let text = format!("<b>{} {}</b>",
                        tg("6012610604131424315", "🥺"),
                        if ru { "Прощайте!" } else { "Goodbye!" });
                    let _ = bot.send_message(chat_id, &text, Some("HTML"), None).await;
                    let _ = bot.call("leaveChat", json!({"chat_id": chat_id})).await;
                }
                // /mitrich is commented out in the original: no command.
                _ => {
                    // Module bot commands (@bot_command, any framework).
                    // Original process_bot_command: no is_allow gate —
                    // bot commands are public, the handler (and its
                    // security flags in the sidecar) decides; only the
                    // chat blacklist/whitelist delivery gate applies.
                    let cfg_json = system::load_config_json();
                    let ids = |key: &str| cfg_json.get(key)
                        .map(|v| v.ids()).unwrap_or_default();
                    let (allowed, _) = system::chat_allowed(
                        from, chat_id,
                        &ids("allowed_chats"), &ids("ignored_chats"),
                        &ids("blacklisted_users"));
                    if !allowed {
                        return;
                    }
                    let _ = &rules;
                    if let Some(py) = &st.py {
                        let status = py.dispatch_channel(
                            "bot", &cmd.command, &cmd.args,
                            &cmd.message.text, chat_id, from,
                            cmd.message.message_id,
                            json!({"outgoing": false,
                                   "is_private": chat_id > 0}),
                        ).await;
                        if status.found {
                            for output in &status.outputs {
                                match output.kind.as_str() {
                                    "inline_form" | "rich_form" => {
                                        let session = form_session_from_output(
                                            output, st,
                                            output.kind == "rich_form");
                                        send_form(&st.client, st, chat_id,
                                                  session, None,
                                                  output.silent, true).await;
                                    }
                                    "edit" | "reply" | "edit_rich" => {
                                        if output.html.trim().is_empty() {
                                            continue;
                                        }
                                        let kb = py_keyboard(&output.buttons);
                                        let _ = bot.send_message(
                                            chat_id, &output.html,
                                            Some("HTML"),
                                            if kb.is_empty() { None }
                                            else { Some(&kb) }).await;
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        }
        inline::InlineEvent::GuestQuery(guest) => {
            // Guest semantics (dispatcher.py guest_message_handler):
            // first word after the bot mention is the command (owner
            // prefix stripped, case-insensitive, aliases resolve in
            // the sidecar); replying to a guest answer re-runs its
            // command with the whole text as args; permission is
            // is_allow("guest:<cmd>") — owner/sudo/admin or an
            // explicit tsec/group grant, --block wins, no base guest
            // commands (not even man/t). Miss/denied = silence, the
            // guest query is simply never answered.
            let from = guest.caller_user_id.or(guest.from_id).unwrap_or(0);
            let (role, rules, _, _) = st.role_and_rules(from).await;
            let mut name = guest.command.to_lowercase();
            if let Some(stripped) = name.strip_prefix(prefix.as_str()) {
                if !stripped.is_empty() {
                    name = stripped.to_string();
                }
            }
            let mut guest_args = guest.args.clone();
            let known = name == "man" || name == "t" || st.py.as_ref()
                .is_some_and(|py| py.command_meta().iter().any(|m| {
                    m.channel == "guest" && (m.name == name
                        || m.aliases.iter().any(|a| a.to_lowercase() == name))
                }));
            if !known {
                if let Some(reply_id) = guest.reply_to_message_id {
                    let mut map = st.guest_followup.lock().await;
                    map.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(3600));
                    if let Some((cmd, _)) = map.get(&(guest.chat_id, reply_id)) {
                        guest_args = format!("{name} {guest_args}")
                            .trim().to_string();
                        name = cmd.clone();
                    }
                }
            }
            let chat_kind = if guest.chat_id > 0 { "pm" } else { "chat" };
            if name.is_empty()
                || !system::is_allow(&role, &format!("guest:{name}"),
                                     chat_kind, &rules, now_unix())
            {
                return;
            }
            // Remember trigger + pending answer for follow-up replies.
            {
                let mut map = st.guest_followup.lock().await;
                map.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(3600));
                map.insert((guest.chat_id, guest.message_id),
                           (name.clone(), Instant::now()));
                let mut pending = st.guest_pending.lock().await;
                pending.retain(|(_, _, at)| at.elapsed() < Duration::from_secs(3600));
                pending.push((guest.chat_id, name.clone(), Instant::now()));
            }
            if name == "t" {
                // Guest terminal: same per-chat slot streaming as the
                // owner form; edits land on the guest inline message.
                let chat_id = guest.chat_id;
                let background_enabled = term_config().get("background")
                    .and_then(Json::as_bool).unwrap_or(false);
                let (slot_name, background, quiet, cmd) =
                    parse_term_args(&guest_args, background_enabled);
                if cmd.trim().is_empty() {
                    let _ = bot.answer_guest_text(&guest.guest_query_id, "MCUB",
                        &format!("{} <i>{}</i>", tg("5465132703458270101", "🗯"),
                            system::term_str(&lang, "command_not_specified")),
                        Some("HTML"), None).await;
                    return;
                }
                {
                    let slots = st.term_slots.lock().await;
                    if let Some(existing) = slots.get(&(chat_id, slot_name.clone())) {
                        if !*existing.done.lock().unwrap() {
                            let slot_label = if slot_name != "1" {
                                format!(" (@{})", esc(&slot_name))
                            } else { String::new() };
                            let _ = bot.answer_guest_text(&guest.guest_query_id, "MCUB",
                                &format!("{} <i>{}{slot_label}</i>",
                                    tg("5465132703458270101", "🗯"),
                                    system::term_str(&lang, "command_already_running")),
                                Some("HTML"), None).await;
                            return;
                        }
                    }
                }
                match term_spawn_guest(st, chat_id, &slot_name, &cmd, quiet, background, &lang, true).await {
                    Ok(slot) => {
                        // Guest rich: the bot reply becomes the card
                        // (stop button while running); plain otherwise.
                        let kb = if slot.cfg.rich_mode {
                            term_rich_keyboard(&slot, &lang)
                        } else {
                            term_keyboard(&slot, &lang)
                        };
                        let sent = bot.answer_guest_text(
                            &guest.guest_query_id, "MCUB",
                            &term_render(&slot, &lang), Some("HTML"), Some(&kb),
                        ).await;
                        if let Ok(value) = sent {
                            if let Some(inline_id) = value
                                .get("inline_message_id")
                                .and_then(Json::as_str).map(str::to_string)
                            {
                                if slot.cfg.rich_mode {
                                    *slot.target.lock().await =
                                        Some(TermTarget::RichForm { inline_id });
                                } else if let Some(token) =
                                    st.cfg.lock().await.inline_bot_token.clone()
                                {
                                    *slot.target.lock().await =
                                        Some(TermTarget::Form { token, inline_id });
                                }
                                term_edit(st, &slot, &lang).await;
                            }
                        }
                    }
                    Err(e) => {
                        let _ = bot.answer_guest_text(&guest.guest_query_id, "MCUB",
                            &format!("{} <i>{}</i> <code>{}</code>",
                                tg("5465132703458270101", "🗯"),
                                system::term_str(&lang, "launch_error"),
                                esc(&e)),
                            Some("HTML"), None).await;
                    }
                }
                return;
            }
            if name == "man" {
                // man.py guest_man_handler: rich detail/search,
                // rich list with pagination only when it overflows.
                sync_man_meta(st);
                let rich_html = system::man_rich_html(&guest_args, &prefix, &lang, 0);
                // Placeholder until the rich edit lands; never the
                // plain blockquote conversion of the rich list.
                let plain = if lang == "ru" {
                    "📚 Открываю man…".to_string()
                } else {
                    "📚 Opening man…".to_string()
                };
                let query: Vec<&str> = guest_args.split_whitespace()
                    .filter(|w| *w != "-f").collect();
                let kb = if query.is_empty()
                    && system::man_user_module_count(false)
                        > system::man_per_page_value()
                {
                    Some(py_keyboard(&system_buttons(
                        system::man_buttons(0, &lang),
                    )))
                } else {
                    None
                };
                let empty_kb = inline::InlineKeyboard::new();
                let sent = bot.answer_guest_text(
                    &guest.guest_query_id, "MCUB", &plain, Some("HTML"),
                    kb.as_ref(),
                ).await;
                if let Ok(value) = sent {
                    if let Some(inline_id) = value.get("inline_message_id")
                        .and_then(Json::as_str)
                    {
                        rich_edit_inline_kb(
                            st, inline_id, &rich_html,
                            kb.as_ref().unwrap_or(&empty_kb),
                        ).await;
                    }
                }
                return;
            }
            // Module guest command: guest channel only. Handler
            // reply()/edit() output becomes the single guest answer
            // (original: reply() = setBotGuestChatResult); buttons
            // ride along, forms answer with their text+keyboard and
            // keep working via callback edits of the inline message.
            let Some(py) = &st.py else { return };
            let status = py.dispatch_channel(
                "guest", &name, &guest_args, &guest.text,
                guest.chat_id, from, guest.message_id,
                json!({"outgoing": false,
                       "is_private": guest.chat_id > 0,
                       "guest_query_id": guest.guest_query_id,
                       "reply_to_msg_id": guest.reply_to_message_id}),
            ).await;
            if !status.found || status.denied {
                return;
            }
            let mut texts: Vec<String> = Vec::new();
            let mut kb = inline::InlineKeyboard::new();
            for output in &status.outputs {
                match output.kind.as_str() {
                    "edit" | "reply" | "edit_rich"
                    | "inline_form" | "rich_form" => {
                        if !output.html.trim().is_empty() {
                            texts.push(output.html.clone());
                        }
                        let out_kb = py_keyboard(&output.buttons);
                        if !out_kb.is_empty() {
                            kb = out_kb;
                        }
                    }
                    _ => {}
                }
            }
            if texts.is_empty() {
                return;
            }
            let _ = bot.answer_guest_text(
                &guest.guest_query_id, "MCUB", &texts.join("\n\n"),
                Some("HTML"), if kb.is_empty() { None } else { Some(&kb) },
            ).await;
        }
        inline::InlineEvent::CallbackQuery(cb) => {
            let (role, rules, _, _) = st.role_and_rules(cb.from_id).await;
            let privileged = matches!(role.as_str(), "owner" | "sudo" | "admin");
            // Inline guest article Execute (handlers.py
            // _execute_guest_callback): owner only, permission
            // rechecked, then the owner account posts "@bot <cmd>
            // <args>" into the chat so the real guest flow runs.
            if let Some(token) = cb.data.strip_prefix("guest_exec:") {
                let entry = {
                    let mut map = st.guest_exec.lock().await;
                    map.retain(|_, (_, _, _, at)| at.elapsed() < Duration::from_secs(3600));
                    map.remove(token)
                };
                let Some((sender, cmd, invocation, _)) = entry else {
                    let _ = bot.answer_callback_query(&cb.id,
                        Some(if ru { "🚫 Форма устарела" } else { "🚫 Form expired" }),
                        true).await;
                    return;
                };
                if cb.from_id != sender || role != "owner"
                    || !system::is_allow(&role, &format!("guest:{cmd}"),
                                         "", &rules, now_unix())
                {
                    let _ = bot.answer_callback_query(&cb.id,
                        Some(if ru { "🚫 Нет доступа" } else { "🚫 No access" }),
                        true).await;
                    return;
                }
                let chat_id = cb.chat_id.or_else(|| {
                    cb.inline_message_id.as_deref()
                        .and_then(inline::InlineMessageId::parse)
                        .and_then(|id| id.owner_id)
                        .and_then(|owner| {
                            if owner < 0 {
                                Some(-1_000_000_000_000i64 + owner)
                            } else if owner == cb.from_id {
                                Some(owner)
                            } else {
                                None
                            }
                        })
                });
                let username = st.inline_shared.bot_username()
                    .unwrap_or_else(|| "bot".to_string());
                let sent = match chat_id {
                    Some(chat_id) => match resolve_peer_ref(
                        &st.client, &st.ctx.session,
                        &json!({"chat_id": chat_id})).await
                    {
                        Ok(peer_ref) => st.client.send_message(
                            peer_ref,
                            InputMessage::new()
                                .text(format!("@{username} {invocation}")),
                        ).await.is_ok(),
                        Err(_) => false,
                    },
                    None => false,
                };
                let _ = bot.answer_callback_query(&cb.id,
                    if sent { None } else {
                        Some(if ru { "🚫 Не удалось отправить" }
                             else { "🚫 Failed to send" })
                    }, !sent).await;
                return;
            }
            // init/backup wizard callbacks are owner-only.
            if cb.data.starts_with("start_lang_")
                || cb.data.starts_with("backup_")
            {
                if role != "owner" {
                    let _ = bot.answer_callback_query(&cb.id,
                        Some(if ru { "🚫 Нет доступа" } else { "🚫 No access" }), true).await;
                    return;
                }
                handle_init_callback(&bot, st, &cb, ru).await;
                return;
            }
            // System form callbacks (man rich / api_protection / clear
            // confirm): owner/admin/sudo only, rendered by editing the
            // form message; empty keyboard removes the buttons.
            if cb.data.starts_with("inst_") {
                if !privileged {
                    let _ = bot.answer_callback_query(&cb.id,
                        Some(if ru { "🚫 Нет доступа" } else { "🚫 No access" }), true).await;
                    return;
                }
                handle_new_callback(&bot, st, &cb, &prefix, &lang).await;
                return;
            }
            if cb.data.starts_with("lang_") {
                if role != "owner" {
                    let _ = bot.answer_callback_query(&cb.id,
                        Some(if ru { "🚫 Нет доступа" } else { "🚫 No access" }), true).await;
                    return;
                }
                handle_new_callback(&bot, st, &cb, &prefix, &lang).await;
                return;
            }
            if cb.data.starts_with("sec_") {
                if role != "owner" {
                    let _ = bot.answer_callback_query(&cb.id,
                        Some(if ru { "🚫 Нет доступа" } else { "🚫 No access" }), true).await;
                    return;
                }
                handle_new_callback(&bot, st, &cb, &prefix, &lang).await;
                return;
            }
            if cb.data.starts_with("cfg_")
                || cb.data.starts_with("catalog_")
                || cb.data.starts_with("dlm_")
                || cb.data.starts_with("term_exit")
            {
                if !privileged {
                    let _ = bot.answer_callback_query(&cb.id,
                        Some(if ru { "🚫 Нет доступа" } else { "🚫 No access" }), true).await;
                    return;
                }
                handle_new_callback(&bot, st, &cb, &prefix, &lang).await;
                return;
            }
            let system_data = cb.data.starts_with("man_page_")
                || cb.data.starts_with("man_open_")
                || cb.data == "man_close"
                || cb.data == "noop"
                || cb.data.starts_with("api_protection_")
                || cb.data.starts_with("api_prot_mode_")
                || cb.data.starts_with("logs_level_")
                || cb.data.starts_with("logs_confirm_")
                || cb.data == "logs_back"
                || cb.data == "logs_cancel"
                || matches!(cb.data.as_str(),
                    "clear_db" | "clear_modules" | "clear_cache" | "clear_cancel");
            if system_data {
                if !privileged {
                    let _ = bot.answer_callback_query(&cb.id,
                        Some(if ru { "🚫 Нет доступа" } else { "🚫 No access" }), true).await;
                    return;
                }
                handle_system_callback(&bot, st, &cb, &prefix, &lang).await;
                return;
            }
            // Form/entry allow-lists were already enforced by shared
            // polling (CallbackDenied); raw module callbacks additionally
            // require a privileged sender or an explicit grant.
            let granted = rules.iter().any(|r| {
                !r.block && (r.target == format!("callback:{}", cb.data)
                    || r.target == "callback:*" || r.target == "*")
            });
            if !privileged && !granted && cb.form_id.is_none() && cb.handler.is_none() {
                let _ = bot.answer_callback_query(&cb.id,
                    Some(if ru { "🚫 Нет доступа" } else { "🚫 No access" }), true).await;
                return;
            }
            let Some(py) = &st.py else {
                let _ = bot.answer_callback_query(&cb.id, None, false).await;
                return;
            };
            let outputs = py
                .callback(
                    &cb.data,
                    cb.chat_id.unwrap_or(0),
                    cb.from_id,
                    cb.message_id.unwrap_or(0),
                    cb.inline_message_id.as_deref(),
                )
                .await;
            py.refresh_meta().await;
            sync_man_meta(st);
            let target = match (&cb.inline_message_id, cb.chat_id, cb.message_id) {
                (Some(id), _, _) => Some(inline::EditTarget::InlineMessage(id.clone())),
                (None, Some(chat_id), Some(message_id)) => {
                    Some(inline::EditTarget::ChatMessage { chat_id, message_id })
                }
                _ => None,
            };
            let mut answered = false;
            for output in outputs {
                match output.kind.as_str() {
                    "callback_answer" => {
                        let _ = bot
                            .answer_callback_query(&cb.id, Some(&output.text), output.alert)
                            .await;
                        answered = true;
                    }
                    "edit" => {
                        if let Some(target) = &target {
                            let kb = py_keyboard(&output.buttons);
                            // Some(empty) removes the old keyboard.
                            let _ = bot
                                .edit_message_text(
                                    target,
                                    &output.html,
                                    Some("HTML"),
                                    Some(&kb),
                                )
                                .await;
                        }
                    }
                    "edit_rich" => {
                        let mut done = false;
                        if let Some(inline_id) = &cb.inline_message_id {
                            match build_rich(&st.client, &st.ctx, &output.extra, &[]).await {
                                Ok((rich, fallback)) => {
                                    let markup = py_keyboard(&output.buttons)
                                        .to_reply_markup();
                                    match edit_inline_rich(
                                        &st.client, inline_id, rich, &fallback, markup,
                                    ).await {
                                        Ok(()) => done = true,
                                        Err(e) => eprintln!(
                                            " [inline] callback edit_rich failed ({e}); plain edit fallback"),
                                    }
                                }
                                Err(e) => eprintln!(
                                    " [inline] callback edit_rich build failed ({e}); plain edit fallback"),
                            }
                        }
                        if !done {
                            if let Some(target) = &target {
                                let kb = py_keyboard(&output.buttons);
                                let _ = bot.edit_message_text(
                                    target, &output.html, Some("HTML"), Some(&kb),
                                ).await;
                            }
                        }
                    }
                    "inline_form" | "rich_form" => {
                        let session = form_session_from_output(
                            &output, st, output.kind == "rich_form");
                        let chat_id = output.chat_id.or(cb.chat_id).unwrap_or(0);
                        if chat_id != 0 {
                            send_form(&st.client, st, chat_id, session, None,
                                output.silent, true).await;
                        }
                    }
                    "reply" => {
                        let chat_id = output.chat_id.or(cb.chat_id).unwrap_or(0);
                        if chat_id != 0 {
                            let html = py_html_with_buttons(&output.html, &output.buttons);
                            let spec = spec_from_output(&output, st.ctx.premium(), Some(&html));
                            if let Ok(peer_ref) = resolve_peer_ref(&st.client, &st.ctx.session,
                                &json!({"chat_id": chat_id})).await
                            {
                                let _ = send_spec(&st.client, &st.ctx, peer_ref, &spec, None, None).await;
                            }
                        } else if let Some(target) = &target {
                            let kb = py_keyboard(&output.buttons);
                            let _ = bot.edit_message_text(
                                target, &output.html, Some("HTML"), Some(&kb),
                            ).await;
                        }
                    }
                    "delete_form" => {
                        if let (Some(chat_id), Some(message_id)) = (cb.chat_id, cb.message_id) {
                            let _ = bot.delete_message(chat_id, message_id).await;
                        } else if let Some(target) = &target {
                            let empty = inline::InlineKeyboard::new();
                            let _ = bot
                                .edit_message_text(target, "✖️", None, Some(&empty))
                                .await;
                        }
                    }
                    _ => {}
                }
            }
            if !answered {
                let _ = bot.answer_callback_query(&cb.id, None, false).await;
            }
        }
        inline::InlineEvent::InlineQuery(q) => {
            let (role, rules, _, _) = st.role_and_rules(q.from_id).await;
            let privileged = matches!(role.as_str(), "owner" | "sudo" | "admin");
            let first = q.query.split_whitespace().next().unwrap_or("").to_lowercase();
            let granted = !first.is_empty()
                && system::is_allow(&role, &format!("inline:{first}"), "", &rules, now_unix())
                && rules.iter().any(|r| !r.block
                    && (r.target == format!("inline:{first}")
                        || r.target == "inline:*" || r.target == "*"));
            // A guest grant also opens the inline query for that
            // guest command's article (handlers.py process_inline_query).
            let guest_granted = !first.is_empty()
                && system::is_allow(&role, &format!("guest:{}",
                    first.strip_prefix(prefix.as_str())
                        .filter(|c| !c.is_empty()).unwrap_or(&first)),
                    "", &rules, now_unix());
            if !privileged && !granted && !guest_granted {
                let denial = inline::article_result(
                    "denied",
                    if ru { "🚫 Нет доступа" } else { "🚫 No access" },
                    if ru { "🚫 <b>Нет доступа</b>" } else { "🚫 <b>No access</b>" },
                    None, Some("HTML"), None,
                );
                let _ = bot.answer_inline_query(&q.id, vec![denial], 0, true, None).await;
                return;
            }
            if q.query.trim().is_empty() {
                // Rich man or an honest "no inline results" --
                // never the plain blockquote list article.
                if let Err(e) = answer_empty_inline_man(st, &q.id, &prefix, &lang).await {
                    eprintln!(" [inline] empty-query rich man failed ({e})");
                    let menu = inline::article_result(
                        "menu", "MCUB", man_no_inline_text(&lang),
                        None, Some("HTML"), None,
                    );
                    let _ = bot.answer_inline_query(&q.id, vec![menu], 0, true, None).await;
                }
                return;
            }
            if handle_switch_query(&bot, st, &q, &lang).await {
                return;
            }
            let outputs = match &st.py {
                Some(py) => py.inline(&q.query, 0, q.from_id).await,
                None => vec![],
            };
            // Guest article (handlers.py _guest_inline_article): an
            // inline query naming a guest command also offers to run
            // it in guest mode; Execute posts "@bot <cmd> <args>".
            // Shown when the inline handler produced nothing, or
            // appended after its results (has_inline title variant).
            let guest_article = {
                let mut parts = q.query.trim().splitn(2, char::is_whitespace);
                let raw_cmd = parts.next().unwrap_or("").to_lowercase();
                let cmd = raw_cmd.strip_prefix(prefix.as_str())
                    .filter(|c| !c.is_empty()).unwrap_or(&raw_cmd)
                    .to_string();
                let known = cmd == "man" || cmd == "t"
                    || st.py.as_ref().is_some_and(|py| {
                        py.command_meta().iter().any(|m| {
                            m.channel == "guest" && (m.name == cmd
                                || m.aliases.iter()
                                    .any(|a| a.to_lowercase() == cmd))
                        })
                    });
                if known && system::is_allow(
                    &role, &format!("guest:{cmd}"), "", &rules, now_unix())
                {
                    let invocation = q.query.trim().to_string();
                    let token = inline::random_hex(16);
                    {
                        let mut map = st.guest_exec.lock().await;
                        map.retain(|_, (_, _, _, at)|
                            at.elapsed() < Duration::from_secs(3600));
                        map.insert(token.clone(),
                                   (q.from_id, cmd.clone(), invocation.clone(),
                                    Instant::now()));
                    }
                    let kb = inline::InlineKeyboard::new().row(vec![
                        inline::InlineButton::callback(
                            if ru { "Выполнить" } else { "Execute" },
                            format!("guest_exec:{token}")),
                    ]);
                    Some(inline::article_result(
                        "guest_exec",
                        if outputs.is_empty() {
                            if ru { "Guest-команда" } else { "Guest command" }
                        } else if ru { "Также guest-команда" }
                        else { "Also a guest command" },
                        &format!("executive: {}", esc(&invocation)),
                        Some(&format!("@bot {invocation}")),
                        Some("HTML"), Some(&kb),
                    ))
                } else {
                    None
                }
            };
            if outputs.is_empty() {
                if let Some(article) = guest_article {
                    let _ = bot.answer_inline_query(
                        &q.id, vec![article], 0, true, None).await;
                    return;
                }
            }
            // Rich inline articles: answer the whole list over MTProto
            // as the bot (rich results + plain siblings in one
            // setInlineBotResults); Bot API articles below are the
            // logged fallback, not the default.
            let rich_of = |output: &pymodules::PyOutput| -> Option<Json> {
                let rich = if output.rich.is_object() {
                    output.rich.clone()
                } else {
                    output.form.get("article")
                        .and_then(|a| a.get("rich")).cloned()
                        .unwrap_or(Json::Null)
                };
                let has = ["rich_html", "rich_markdown", "rich_blocks_html"]
                    .iter()
                    .any(|k| rich.get(k).and_then(Json::as_str)
                        .is_some_and(|v| !v.trim().is_empty()));
                has.then_some(rich)
            };
            // Sent inline_temp articles carry tg://btn/<temp_id>;
            // remember the ids so the cleanup watcher deletes them.
            for output in outputs.iter().take(50) {
                if let Some(temp_id) =
                    output.form.get("temp_id").and_then(Json::as_str)
                {
                    btn_remember_temp_target(temp_id);
                }
            }
            if outputs.iter().take(50).any(|o| rich_of(o).is_some()) {
                match answer_rich_inline_outputs(st, &q.id, &outputs, &rich_of).await {
                    Ok(()) => return,
                    Err(e) => eprintln!(
                        " [inline] rich inline answer failed ({e}); plain article fallback"),
                }
            }
            let results: Vec<Json> = outputs
                .iter()
                .enumerate()
                .take(50)
                .map(|(i, output)| {
                    let kb = py_keyboard(&output.buttons);
                    let article = output.form.get("article").cloned().unwrap_or(Json::Null);
                    // inline_temp: the result id IS the temp_id, so the
                    // chosen handler can find its entry.
                    let result_id = output.form.get("temp_id").and_then(Json::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("py_{i}"));
                    let title = article.get("title").and_then(Json::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| output.text.chars().take(64).collect());
                    let text = article.get("text").and_then(Json::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| output.html.clone());
                    let description = article.get("description").and_then(Json::as_str);
                    let media_url = article.get("media_url").and_then(Json::as_str)
                        .or_else(|| article.get("photo_url").and_then(Json::as_str))
                        .or_else(|| article.get("url").and_then(Json::as_str)
                            .filter(|u| u.starts_with("http")));
                    let mut result = match media_url {
                        Some(url) => {
                            let mut result = inline::media_result(
                                &result_id,
                                url,
                                inline::MediaType::parse(
                                    article.get("media_kind").and_then(Json::as_str).unwrap_or("photo")),
                                &text,
                                &title,
                                Some("HTML"),
                            );
                            if !kb.is_empty() {
                                result["reply_markup"] = kb.to_json();
                            }
                            if let Some(description) = description {
                                result["description"] = json!(description);
                            }
                            result
                        }
                        None => inline::article_result(
                            &result_id,
                            &title,
                            &text,
                            description,
                            Some("HTML"),
                            if kb.is_empty() { None } else { Some(&kb) },
                        ),
                    };
                    if let Some(thumb) = article.get("thumb_url").and_then(Json::as_str) {
                        result["thumbnail_url"] = json!(thumb);
                    }
                    result
                })
                .collect();
            let mut results = results;
            if let Some(article) = guest_article {
                results.push(article);
            }
            // Always answer, even with an empty list.
            let _ = bot
                .answer_inline_query(&q.id, results, 0, true, None)
                .await;
        }
    }
}


/// man/api_protection/clear form callbacks: edit the form message in
/// place (rich edit attempt for man, Bot API edit fallback), buttons
/// replaced or removed with an explicit empty keyboard.
async fn handle_system_callback(
    bot: &inline::BotApiClient,
    st: &Arc<State>,
    cb: &inline::CallbackEvent,
    prefix: &str,
    lang: &str,
) {
    let target = match (&cb.inline_message_id, cb.chat_id, cb.message_id) {
        (Some(id), _, _) => Some(inline::EditTarget::InlineMessage(id.clone())),
        (None, Some(chat_id), Some(message_id)) => {
            Some(inline::EditTarget::ChatMessage { chat_id, message_id })
        }
        _ => None,
    };
    let edit = |text: String, kb: inline::InlineKeyboard| {
        let bot = bot.clone();
        let target = target.clone();
        async move {
            if let Some(target) = &target {
                let _ = bot.edit_message_text(target, &text, Some("HTML"), Some(&kb)).await;
            }
        }
    };
    let data = cb.data.as_str();
    if data == "noop" {
        let _ = bot.answer_callback_query(&cb.id, None, false).await;
        return;
    }
    if data == "man_close" {
        if let Some(form_id) = &cb.form_id {
            st.inline_shared.forms.remove(form_id);
        }
        if let (Some(chat_id), Some(message_id)) = (cb.chat_id, cb.message_id) {
            // Close deletes the form message (original man.py).
            if api_gate("DeleteMessages").is_ok() {
                if let Ok(peer_ref) = resolve_peer_ref(&st.client, &st.ctx.session,
                    &json!({"chat_id": chat_id})).await
                {
                    let _ = st.client.delete_messages(peer_ref, &[message_id as i32]).await;
                }
            }
        } else {
            edit("Closed".to_string(), inline::InlineKeyboard::new()).await;
        }
        let _ = bot.answer_callback_query(&cb.id, None, false).await;
        return;
    }
    if data.starts_with("man_page_") || data.starts_with("man_open_") {
        if let Some(rich_html) = system::man_callback(data, prefix, lang) {
            let page: usize = data.strip_prefix("man_page_")
                .and_then(|n| n.parse().ok()).unwrap_or(0);
            let buttons = if data.starts_with("man_page_") {
                system_buttons(system::man_buttons(page, lang))
            } else {
                man_detail_buttons(lang)
            };
            // Rich edit of the inline message; retry once (bot
            // MTProto client may still be coming up after restart).
            // An inline rich form must NEVER fall back to the plain
            // Bot API edit: that edit succeeds and permanently
            // replaces the rich page with the plain design (man
            // pagination bug). Original edit_rich propagates the
            // error instead (fallback=False); keep the current
            // rich page and tell the presser it did not change.
            let mut done = false;
            if let Some(inline_id) = &cb.inline_message_id {
                done = rich_edit_inline_kb(
                    st, inline_id, &rich_html, &py_keyboard(&buttons),
                ).await;
                if !done {
                    tokio::time::sleep(Duration::from_millis(600)).await;
                    done = rich_edit_inline_kb(
                        st, inline_id, &rich_html, &py_keyboard(&buttons),
                    ).await;
                }
                if !done {
                    let _ = bot.answer_callback_query(
                        &cb.id,
                        Some(if lang == "ru" {
                            "Не удалось обновить страницу, дизайн сохранён"
                        } else {
                            "Page update failed, rich page kept"
                        }),
                        true,
                    ).await;
                    return;
                }
            }
            if !done {
                // No inline_message_id: there is no rich surface
                // to edit. Never fall back to the plain blockquote
                // conversion of the rich list; say so instead.
                let _ = bot.answer_callback_query(
                    &cb.id,
                    Some(man_no_inline_text(lang)),
                    true,
                ).await;
                return;
            }
            // Session follows the visible page only after the
            // edit landed; a failed rich edit keeps both on the
            // previous page.
            if let Some(form_id) = &cb.form_id {
                let rich_clone = rich_html.clone();
                let kb = py_keyboard(&buttons);
                st.inline_shared.forms.update(form_id, move |session| {
                    session.rich_text = Some(rich_clone);
                    session.keyboard = Some(kb);
                });
            }
        }
        let _ = bot.answer_callback_query(&cb.id, None, false).await;
        return;
    }
    if data == "api_protection_yes" {
        let (text, rows) = system::api_protection_mode_form(lang);
        edit(text, py_keyboard(&system_buttons(rows))).await;
        let _ = bot.answer_callback_query(&cb.id, None, false).await;
        return;
    }
    if data.starts_with("api_protection_") || data.starts_with("api_prot_mode_") {
        if let Some(text) = system::api_protection_callback(data, lang) {
            edit(text, inline::InlineKeyboard::new()).await;
        }
        let _ = bot.answer_callback_query(&cb.id, None, false).await;
        return;
    }
    if data.starts_with("logs_") {
        logs_callback(bot, st, cb, lang).await;
        return;
    }
    if let Some(kind) = data.strip_prefix("clear_") {
        if kind == "cancel" {
            // Original quirk: cancel leaves the form in place.
            let _ = bot.answer_callback_query(&cb.id, None, false).await;
            return;
        }
        let _guard = st.install_lock.lock().await;
        if let Some(text) = system::clear_callback(kind, lang) {
            if kind == "modules" {
                if let Some(py) = &st.py {
                    let _ = py.reload().await;
                }
                sync_man_meta(st);
            } else if kind == "cache" {
                st.seen.lock().await.clear();
            }
            edit(text, inline::InlineKeyboard::new()).await;
        }
        let _ = bot.answer_callback_query(&cb.id, None, false).await;
        return;
    }
    let _ = bot.answer_callback_query(&cb.id, None, false).await;
}

/// `/init` wizard callbacks: language choice, then auto-backup setup.
async fn handle_init_callback(
    bot: &inline::BotApiClient,
    st: &Arc<State>,
    cb: &inline::CallbackEvent,
    ru: bool,
) {
    let target = match (&cb.inline_message_id, cb.chat_id, cb.message_id) {
        (Some(id), _, _) => Some(inline::EditTarget::InlineMessage(id.clone())),
        (None, Some(chat_id), Some(message_id)) => {
            Some(inline::EditTarget::ChatMessage { chat_id, message_id })
        }
        _ => None,
    };
    let edit = |text: String, kb: Option<inline::InlineKeyboard>| {
        let bot = bot.clone();
        let target = target.clone();
        async move {
            if let Some(target) = &target {
                let _ = bot.edit_message_text(target, &text, Some("HTML"), kb.as_ref()).await;
            }
        }
    };
    if let Some(new_lang) = cb.data.strip_prefix("start_lang_") {
        let new_lang = if new_lang == "ru" { "ru" } else { "en" };
        {
            let mut c = st.cfg.lock().await;
            c.language = new_lang.to_string();
            save_config(&c);
        }
        std::env::set_var("RCUB_LANG", new_lang);
        if let Some(py) = &st.py {
            let _ = py.set_language(new_lang).await;
        }
        let ru = new_lang == "ru";
        let text = if ru {
            format!("<b>{} Привет, MCUC установлен!</b>\n\n<b>Основные команды:</b>\n<blockquote>Установить префикс: <code>.setprefix новый_префикс</code>\nЛоги: <code>.logs</code>\nИнфо: <code>.info</code>\nПинг: <code>.ping</code></blockquote>\n\n<b>Управление модулями:</b>\n<blockquote>Загрузить: <code>.iload</code>\nУдалить: <code>.um [название]</code>\nСписок репо: <code>.dlm</code></blockquote>\n",
                tg("6012620675829734836", "❤️"))
        } else {
            format!("<b>{} Hello, MCUB installed!</b>\n\n<b>Main commands:</b>\n<blockquote>Set prefix: <code>.setprefix new_prefix</code>\nLogs: <code>.logs</code>\nInfo: <code>.info</code>\nPing: <code>.ping</code></blockquote>\n\n<b>Module management:</b>\n<blockquote>Load: <code>.iload</code>\nRemove: <code>.um [module_name]</code>\nRepo list: <code>.dlm</code></blockquote>\n",
                tg("6012620675829734836", "❤️"))
        };
        let kb = inline::InlineKeyboard::new().row(vec![
            inline::InlineButton::url(
                if ru { "Репозиторий" } else { "Repository" },
                "https://github.com/hairpin01/MCUB-fork"),
        ]);
        edit(text, Some(kb)).await;
        let _ = bot.answer_callback_query(&cb.id, None, false).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let kb = inline::InlineKeyboard::new().row(vec![
            inline::InlineButton::callback(if ru { "Да" } else { "Yes" }, "backup_setup_yes")
                .with_style(inline::ButtonStyle::Success),
            inline::InlineButton::callback(if ru { "Нет" } else { "No" }, "backup_setup_no")
                .with_style(inline::ButtonStyle::Danger),
        ]);
        let text = format!("<b>{}</b>\n\n{} {}",
            if ru { "Настройка авто-бэкапа" } else { "Auto-backup setup" },
            tg("6012610604131424315", "🥺"),
            if ru { "Включить авто-бэкап?" } else { "Enable auto-backup?" });
        let _ = bot.send_message(cb.from_id, &text, Some("HTML"), Some(&kb)).await;
        return;
    }
    match cb.data.as_str() {
        "backup_setup_yes" => {
            let kb = inline::InlineKeyboard::new()
                .row(vec!["2", "4", "6"].into_iter().map(|h| {
                    inline::InlineButton::callback(format!("{h}h"), format!("backup_interval:{h}"))
                        .with_style(inline::ButtonStyle::Primary)
                }).collect())
                .row(vec!["12", "24"].into_iter().map(|h| {
                    inline::InlineButton::callback(format!("{h}h"), format!("backup_interval:{h}"))
                        .with_style(inline::ButtonStyle::Primary)
                }).collect())
                .row(vec![inline::InlineButton::callback(
                    if ru { "Пропустить" } else { "Skip" }, "backup_skip")
                    .with_style(inline::ButtonStyle::Primary)]);
            edit(format!("<b>{}</b>\n\n{}",
                if ru { "Настройка авто-бэкапа" } else { "Auto-backup setup" },
                if ru { "Выберите интервал:" } else { "Select interval:" }),
                Some(kb)).await;
        }
        "backup_setup_no" | "backup_skip" => {
            edit(format!("<b>{}</b>\n\n{}",
                if ru { "Настройка авто-бэкапа" } else { "Auto-backup setup" },
                if ru { "Авто-бэкап выключен" } else { "Auto-backup disabled" }),
                None).await;
            if cb.data == "backup_skip" {
                let _ = bot.answer_callback_query(&cb.id,
                    Some(if ru { "Авто-бэкап выключен" } else { "Auto-backup disabled" }),
                    true).await;
                return;
            }
        }
        data if data.starts_with("backup_interval:") => {
            let hours: i64 = data["backup_interval:".len()..].parse().unwrap_or(24);
            {
                let mut c = st.cfg.lock().await;
                c.extra.insert("backup_interval_hours".into(), json!(hours));
                c.extra.insert("enable_auto_backup".into(), json!(true));
                save_config(&c);
            }
            edit(format!("<b>{}</b>\n\n{} {} ({hours}h)",
                if ru { "Настройка авто-бэкапа" } else { "Auto-backup setup" },
                tg("6012423240478103267", "🥰"),
                if ru { "Авто-бэкап включён" } else { "Auto-backup enabled" }),
                None).await;
        }
        _ => {}
    }
    let _ = bot.answer_callback_query(&cb.id, None, false).await;
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("RCUB {VERSION} author: @buthot");
        return;
    }
    if args.iter().any(|a| a == "--commands") {
        for c in COMMANDS { println!("{} {} {} {}", c.module, c.channel, c.name, c.doc_en); }
        return;
    }
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    if let Err(e) = rt.block_on(async_main()) {
        eprintln!(" [root]: Error: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod integrator_tests {
    use super::*;

    #[test]
    fn btn_cleanup_deletes_will_be_deleted_article() {
        use grammers_tl_types::{enums::MessageEntity as E, types as t};
        let entities = vec![
            E::Bold(t::MessageEntityBold { offset: 0, length: 2 }),
            E::TextUrl(t::MessageEntityTextUrl {
                offset: 3, length: 5,
                url: "tg://btn/fcfg_confirm_abcd1234".into(),
            }),
            E::TextUrl(t::MessageEntityTextUrl {
                offset: 9, length: 5,
                url: "https://example.com".into(),
            }),
        ];
        let ids = btn_form_ids_from_entities(&entities);
        assert_eq!(ids, vec!["fcfg_confirm_abcd1234".to_string()]);
        let exists = |id: &str| id.starts_with("fcfg_confirm_");
        // Own message via our inline bot: delete.
        assert!(btn_cleanup_should_delete(true, Some(42), Some(42), &ids, exists));
        // Someone else's message: never.
        assert!(!btn_cleanup_should_delete(false, Some(42), Some(42), &ids, exists));
        // Via a different bot: never.
        assert!(!btn_cleanup_should_delete(true, Some(7), Some(42), &ids, exists));
        // Not via bot at all: never.
        assert!(!btn_cleanup_should_delete(true, None, Some(42), &ids, exists));
        // Bot id unknown yet: our fcfg namespace still deletes,
        // a generic temp id does not.
        assert!(btn_cleanup_should_delete(true, Some(42), None, &ids, exists));
        let generic = vec!["temp123".to_string()];
        assert!(!btn_cleanup_should_delete(true, Some(42), None, &generic, exists));
        assert!(btn_cleanup_should_delete(
            true, Some(42), Some(42), &generic, |id| id == "temp123"));
        assert!(!btn_cleanup_should_delete(
            true, Some(42), Some(42), &generic, |_| false));
        assert!(!btn_cleanup_should_delete(true, Some(42), Some(42), &[], exists));
    }

    #[test]
    fn tester_start_emoji_migration_to_href() {
        let mut cfg = placeholder_config();
        cfg.extra.insert("module_configs".into(), json!({
            "tester": {
                "start_emoji": "<tg-emoji emoji-id=\"5334673106202010226\">✏️</tg-emoji>",
                "start_emoji_dynamically": "{\"low_emoji\": \"🛰\", \"high_emoji\": \"<tg-emoji emoji-id=\\\"5350813992732338949\\\">🐢</tg-emoji>\"}"
            }
        }));
        assert!(migrate_tester_start_emoji_href(&mut cfg));
        let tester = &cfg.extra["module_configs"]["tester"];
        assert_eq!(tester["start_emoji"],
            json!("<a href=\"tg://emoji?id=5334673106202010226\">✏️</a>"));
        let dynamic = tester["start_emoji_dynamically"].as_str().unwrap();
        assert!(dynamic.contains("tg://emoji?id=5321304062715517873"), "{dynamic}");
        assert!(dynamic.contains("tg://emoji?id=5350813992732338949"), "{dynamic}");
        assert!(!dynamic.contains("<tg-emoji"), "{dynamic}");
        // Idempotent: second run changes nothing.
        assert!(!migrate_tester_start_emoji_href(&mut cfg));
    }

    #[test]
    fn inline_transport_error_log_throttle() {
        // A single transient TLS EOF stays silent; a persistent
        // failure (5th) is visible, repeats are throttled.
        assert!(!inline_error_log_due(1));
        assert!(!inline_error_log_due(4));
        assert!(inline_error_log_due(5));
        assert!(!inline_error_log_due(29));
        assert!(inline_error_log_due(30));
        assert!(inline_error_log_due(60));
    }

    #[test]
    fn placeholder_detection() {
        assert!(config_is_placeholder(&placeholder_config()));
        let mut cfg = placeholder_config();
        cfg.api_id = 42;
        cfg.api_hash = "realhash".into();
        cfg.phone = Some("+70000000000".into());
        assert!(!config_is_placeholder(&cfg));
    }


    #[test]
    fn cfg_long_value_pending_decision_and_emoji() {
        assert_eq!(cfg_pending_decision("отмена", "."),
            CfgPendingDecision::Cancel);
        assert_eq!(cfg_pending_decision(" Cancel ", "."),
            CfgPendingDecision::Cancel);
        assert_eq!(cfg_pending_decision(".ping", "."),
            CfgPendingDecision::Command);
        assert_eq!(cfg_pending_decision(" .starts with dot value", "."),
            CfgPendingDecision::Capture);
        assert_eq!(cfg_pending_decision("<b>long</b>", "."),
            CfgPendingDecision::Capture);
        // CustomEmoji entity (UTF-16 offsets) -> href form stored.
        let text = "a 🔥 b";
        let out = cfg_value_from_message(text, &[(2, 2, 12345)]);
        assert_eq!(out, "a <a href=\"tg://emoji?id=12345\">🔥</a> b");
        // Raw HTML passes through untouched.
        let html = "<a href=\"tg://emoji?id=9\">✏️</a> x";
        assert_eq!(cfg_value_from_message(html, &[]), html);
    }

    #[test]
    fn info_banner_plan_like_original() {
        let exists = |p: &str| p == "img/info.png" || p == "/tmp/banner.jpg";
        // URL + quote -> webpage media; URL alone -> photo upload.
        assert_eq!(
            info_banner_plan("https://x/y.jpg", true, exists).0,
            Some(InfoBanner::WebPage("https://x/y.jpg".into())));
        assert_eq!(
            info_banner_plan("https://x/y.jpg", false, exists).0,
            Some(InfoBanner::PhotoUrl("https://x/y.jpg".into())));
        // Existing local path -> photo file.
        assert_eq!(
            info_banner_plan("/tmp/banner.jpg", true, exists).0,
            Some(InfoBanner::PhotoFile("/tmp/banner.jpg".into())));
        // Non-empty garbage -> img/info.png fallback.
        let (banner, effective) = info_banner_plan("nope", false, exists);
        assert_eq!(banner, Some(InfoBanner::PhotoFile("img/info.png".into())));
        assert_eq!(effective, "img/info.png");
        // Empty -> no banner; garbage without default -> none,
        // but rich_files still gets the raw value (original).
        assert_eq!(info_banner_plan("", true, exists).0, None);
        let (banner, effective) =
            info_banner_plan("nope", false, |_| false);
        assert_eq!(banner, None);
        assert_eq!(effective, "nope");
        // Bool stored as string still reads.
        assert!(info_cfg_bool(&json!({"k": "true"}), "k"));
        assert!(!info_cfg_bool(&json!({"k": "false"}), "k"));
        assert!(info_cfg_bool(&json!({"k": true}), "k"));
        // Rich files: only referenced ids, banner_url injected.
        let entries = info_rich_file_entries(
            "<img src=\"tg://photo?id=banner_url\"/> <img src=\"tg://photo?id=hero\"/>",
            &json!({"hero": "https://x/h.jpg", "stale": "https://x/s.jpg"}),
            "https://x/banner.jpg",
        );
        assert_eq!(entries.len(), 2, "{entries:?}");
        assert!(entries.iter().any(|e| e["id"] == "banner_url"
            && e["file_url"] == "https://x/banner.jpg"));
        assert!(entries.iter().any(|e| e["id"] == "hero"));
    }

    #[test]
    fn fcfg_set_redraws_form_from_live_config() {
        // Temp config via RCUB_CONFIG (restored after): kernel key
        // aaa_key sorts first, so its key view is cfg_view_0.
        let dir = std::env::temp_dir().join(format!(
            "rcub-cfg-live-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, r#"{"aaa_key":"old_value","zzz":1}"#).unwrap();
        let prev = std::env::var("RCUB_CONFIG").ok();
        std::env::set_var("RCUB_CONFIG", &path);

        let confirm = FcfgConfirm {
            action: "set".into(),
            module: None,
            key: "aaa_key".into(),
            value: json!("new_value"),
            subkey: None,
            index: None,
            back_data: "cfg_view_0".into(),
        };
        // Before the set the form shows the old value...
        let (before, _, rich) =
            fcfg_refreshed_form(&confirm, ".", "en").expect("key view");
        assert!(before.contains("old_value"), "{before}");
        assert!(rich);
        // ...the write lands in the live config...
        let _ = fcfg_apply_confirm(&confirm, "en");
        assert_eq!(fcfg_current_value(None, "aaa_key"),
            Some(json!("new_value")));
        // ...and the form re-rendered after the set (what the
        // chosen handler edits into the same messages) already
        // shows the new value, no re-entry needed.
        let (after, kb, _) =
            fcfg_refreshed_form(&confirm, ".", "en").expect("key view");
        assert!(after.contains("new_value"), "{after}");
        assert!(!after.contains("old_value"), "{after}");
        assert!(!kb.rows.is_empty());

        // Saved form messages: original form + chosen article
        // both tracked for the same key view, reveal aliases to
        // cfg_view, non-key screens are not tracked.
        cfg_forget_form_message("cfg_view_0");
        cfg_remember_form_message("cfg_view_0", "form-inline-1");
        cfg_remember_form_message("cfg_reveal_0", "chosen-inline-2");
        cfg_remember_form_message("cfg_menu", "menu-inline");
        assert_eq!(cfg_saved_form_messages("cfg_view_0"),
            vec!["form-inline-1".to_string(),
                 "chosen-inline-2".to_string()]);
        assert!(cfg_saved_form_messages("cfg_menu").is_empty());
        cfg_forget_form_message("cfg_view_0");


        // ---- long values (>1000 chars HTML) end to end ----
        let long_html = format!(
            "<b>{}</b> <a href=\"tg://emoji?id=5334673106202010226\">✏️</a> {}конец",
            "длинный ".repeat(80),
            "текст ".repeat(80),
        );
        assert!(long_html.chars().count() > 1000);
        // 1) Pending long input (the 📝 button path) for a
        // module string key: same typing as fcfg set, stored
        // whole, was/now and key view show it whole.
        let pending = CfgPending {
            module: Some("MCUB_info".into()),
            key: "info_custom_text".into(),
            back_data: "cfg_mview_0_3".into(),
            action: "set".into(),
            chat_id: Some(1),
            from_id: 1,
            expires: Instant::now() + CFG_PENDING_TTL,
        };
        let confirm = cfg_pending_confirm(&pending, &long_html, "ru")
            .expect("pending confirm");
        assert_eq!(confirm.value, json!(long_html));
        let (was_now, _) = fcfg_apply_confirm(&confirm, "ru");
        assert!(was_now.contains(&esc(&long_html)),
            "was/now must show the full value");
        let on_disk = std::fs::read_to_string(&path).unwrap();
        let disk_cfg: Json = serde_json::from_str(&on_disk).unwrap();
        assert_eq!(
            disk_cfg["module_configs"]["MCUB_info"]["info_custom_text"],
            json!(long_html),
            "config.json holds the value whole");
        let view = system::cfg_key_text(
            Some("MCUB_info"), "info_custom_text", false, "ru")
            .expect("key view");
        assert!(view.contains(&esc(&long_html)),
            "key view must show the full value");
        // 2) List/dict long add/set through the same pending.
        let mut cfg_now = read_config_value();
        cfg_now["aaa_list"] = json!(["short"]);
        cfg_now["aaa_dict"] = json!({});
        write_config_value(&cfg_now);
        let mk_pending = |action: &str| CfgPending {
            module: None,
            key: if action.starts_with("list") {
                "aaa_list".into()
            } else {
                "aaa_dict".into()
            },
            back_data: "cfg_view_0".into(),
            action: action.into(),
            chat_id: None,
            from_id: 1,
            expires: Instant::now() + CFG_PENDING_TTL,
        };
        let c = cfg_pending_confirm(
            &mk_pending("list_add"), &long_html, "ru").unwrap();
        let _ = fcfg_apply_confirm(&c, "ru");
        let c = cfg_pending_confirm(
            &mk_pending("list_set"), &format!("0 {long_html}"), "ru")
            .unwrap();
        let _ = fcfg_apply_confirm(&c, "ru");
        assert!(cfg_pending_confirm(
            &mk_pending("list_set"), &format!("9 {long_html}"), "ru")
            .is_err());
        let c = cfg_pending_confirm(
            &mk_pending("dict_add"),
            &format!("sub {long_html}"), "ru").unwrap();
        let _ = fcfg_apply_confirm(&c, "ru");
        let disk_cfg: Json = serde_json::from_str(
            &std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(disk_cfg["aaa_list"][0], json!(long_html));
        assert_eq!(disk_cfg["aaa_list"][1], json!(long_html));
        assert_eq!(disk_cfg["aaa_dict"]["sub"], json!(long_html));
        // 3) .fcfg command with a long HTML value: quotes and
        // spacing survive verbatim, output shows it whole.
        let out = system::handle_system(
            "fcfg",
            &format!("MCUB_info info_custom_text {long_html}"),
            ".", "ru").expect("fcfg output");
        assert!(out.contains(&esc(&long_html)),
            "fcfg output must show the full value: {out}");
        let disk_cfg: Json = serde_json::from_str(
            &std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            disk_cfg["module_configs"]["MCUB_info"]["info_custom_text"],
            json!(long_html));
        // 4) Button labels carry the full key name (no 15 cut).
        let mut cfg_now = read_config_value();
        cfg_now["a_very_long_kernel_key_name_here"] = json!("v");
        write_config_value(&cfg_now);
        let (_, kb, _) = cfg_screen("cfg_kernel_0", ".", "ru")
            .expect("kernel list");
        let labels: Vec<&str> = kb.rows.iter().flatten()
            .map(|b| b.text.as_str()).collect();
        assert!(labels.contains(&"a_very_long_kernel_key_name_here"),
            "{labels:?}");
        // 5) The 📝 long button is present in the module key view.
        let names = cfg_module_names();
        let midx = names.iter().position(|n| n == "MCUB_info").unwrap();
        let keys = cfg_module_keys("MCUB_info");
        let kidx = keys.iter()
            .position(|k| k == "info_custom_text").unwrap();
        let (_, kb, _) = cfg_screen(
            &format!("cfg_mview_{midx}_{kidx}"), ".", "ru")
            .expect("module key view");
        let labels: Vec<&str> = kb.rows.iter().flatten()
            .map(|b| b.text.as_str()).collect();
        assert!(labels.iter().any(|l| l.contains("Длинное значение")),
            "{labels:?}");

        match prev {
            Some(v) => std::env::set_var("RCUB_CONFIG", v),
            None => std::env::remove_var("RCUB_CONFIG"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn guest_pipeline_every_segment_checked() {
        // audit_full/15 #1: admin -> sudo through the second segment.
        let aliases = HashMap::new();
        let allowed = |text: &str, role: &str| {
            guest_command_allowed(text, ".", &aliases, role, "chat", &[])
        };
        assert!(allowed(".ping", "admin"));
        assert!(allowed(".ping | .ping", "admin"));
        assert!(!allowed(".ping | .addsudo 123", "admin"));
        assert!(!allowed(".ping && .tsec 123 userbot:t", "admin"));
        assert!(!allowed(".ping || .sgroup grant x 123", "admin"));
        assert!(!allowed(".addsudo 123", "admin"));
        assert!(!allowed(".ping | .sec 123", "sudo"));
        assert!(allowed(".ping | .addsudo 123", "sudo"));
        // Alias smuggling: target and $args forms.
        let mut aliases = HashMap::new();
        aliases.insert("x".to_string(), "ping $args".to_string());
        aliases.insert("y".to_string(), "addsudo".to_string());
        assert!(!guest_command_allowed(
            ".x | .addsudo 123", ".", &aliases, "admin", "chat", &[]));
        assert!(!guest_command_allowed(
            ".ping | .y 123", ".", &aliases, "admin", "chat", &[]));
        assert!(guest_command_allowed(
            ".x hello", ".", &aliases, "admin", "chat", &[]));
    }

    #[test]
    fn sudo_personal_prefix_normalizes_to_global() {
        // setprefix ! <sudo id>: "!ping" in a group must dispatch,
        // the global ".ping" keeps working too, and the owner copy
        // is normalized to the global prefix (pipeline included).
        let owners = serde_json::json!({"42": "!", "43": "."});
        let cands = sender_prefixes(Some(&owners), 42, ".");
        assert_eq!(cands, vec!["!".to_string(), ".".to_string()]);
        assert_eq!(matched_prefix("!ping", &cands), Some("!"));
        assert_eq!(matched_prefix(".ping", &cands), Some("."));
        assert_eq!(matched_prefix("ping", &cands), None);
        assert_eq!(normalize_command_prefix("!ping", "!", "."), ".ping");
        assert_eq!(
            normalize_command_prefix("!ping | !id", "!", "."),
            ".ping | .id");
        assert_eq!(normalize_command_prefix(".ping", ".", "."), ".ping");
        // No personal prefix: only the global one.
        assert_eq!(sender_prefixes(Some(&owners), 99, "."),
                   vec![".".to_string()]);
        assert_eq!(sender_prefixes(None, 42, "."), vec![".".to_string()]);
        // Security gate is prefix-independent: admin with a
        // personal prefix still cannot reach sudo commands.
        let aliases = HashMap::new();
        assert!(guest_command_allowed("!ping", "!", &aliases, "admin", "chat", &[]));
        assert!(!guest_command_allowed("!addsudo 1", "!", &aliases, "admin", "chat", &[]));
        assert!(!guest_command_allowed("!ping | !addsudo 1", "!", &aliases, "admin", "chat", &[]));
        assert!(guest_command_allowed("!addsudo 1", "!", &aliases, "sudo", "chat", &[]));
        assert!(!guest_command_allowed("!sec 1", "!", &aliases, "sudo", "chat", &[]));
    }

    #[test]
    fn guest_cheap_gate_alphanumeric_personal_prefix() {
        // Sudo with personal prefix "w": wman/wping in group and
        // PM died at the cheap gate when in-memory owner_prefixes
        // lagged config.json (only symbol-led text passed).
        let mem = vec![".".to_string()];
        let known = |name: &str| matches!(name, "man" | "ping");
        assert!(guest_cheap_gate("wman", &mem, false, known));
        assert!(guest_cheap_gate("wping", &mem, false, known));
        assert!(guest_cheap_gate(".ping", &mem, false, known));
        assert!(guest_cheap_gate("!ping", &mem, false, known));
        assert!(guest_cheap_gate("wman", &mem, true, known));
        // Ordinary words stay out (no config reads for group chat).
        assert!(!guest_cheap_gate("hello", &mem, false, known));
        assert!(!guest_cheap_gate("wxyz", &mem, false, known));
        assert!(!guest_cheap_gate("", &mem, false, known));
    }

    #[test]
    fn alias_with_old_prefix_resolves() {
        let mut aliases = HashMap::new();
        aliases.insert("?p".to_string(), "?ping".to_string());
        aliases.insert("q".to_string(), ".ping".to_string());
        assert_eq!(resolve_alias("p", "", &aliases).0, "ping");
        assert_eq!(resolve_alias("q", "", &aliases).0, "ping");
    }

    #[test]
    fn mcub_import_merges_account_fields() {
        let mut cfg = placeholder_config();
        let source = serde_json::json!({
            "api_id": 42,
            "api_hash": "secret-hash",
            "phone": "+70000000000",
            "command_prefix": "?",
            "language": "ru",
            "inline_bot_token": "123:secret",
            "inline_bot_username": "@somebot",
        });
        let imported = import_mcub_fields(&mut cfg, &source);
        assert_eq!(cfg.api_id, 42);
        // Base prefix stays "." even when MCUB config says "?".
        assert_eq!(cfg.command_prefix, ".");
        assert_eq!(cfg.language, "ru");
        assert_eq!(cfg.inline_bot_username.as_deref(), Some("somebot"));
        assert!(imported.contains(&"api_hash"));
        // Placeholder source must not import.
        let mut cfg2 = placeholder_config();
        let bad = serde_json::json!({
            "api_id": PLACEHOLDER_API_ID,
            "api_hash": PLACEHOLDER_API_HASH,
            "phone": PLACEHOLDER_PHONE,
        });
        assert!(import_mcub_fields(&mut cfg2, &bad).is_empty());
        assert!(config_is_placeholder(&cfg2));
    }

    #[test]
    fn prefix_base_v4_rolls_w_back_to_dot() {
        let mut cfg = placeholder_config();
        cfg.command_prefix = "w".into();
        cfg.extra.insert("prefix_base_v3".into(), serde_json::json!(true));
        cfg.extra.insert("owner_prefixes".into(),
            serde_json::json!({"111": "w", "222": "!"}));
        assert!(migrate_prefix_base(&mut cfg));
        assert_eq!(cfg.command_prefix, ".");
        assert_eq!(cfg.extra["owner_prefixes"]["111"], "w");
        assert_eq!(cfg.extra["owner_prefixes"]["222"], "!");
        assert_eq!(cfg.extra["prefix_base_v4"], true);
        assert_eq!(cfg.extra["prefix_base_v6"], true);
        // Explicit .setprefix w after v6 persists (writer sets v6).
        cfg.command_prefix = "w".into();
        assert!(!migrate_prefix_base(&mut cfg));
        assert_eq!(cfg.command_prefix, "w");
        // v6: a config that already ran v5 with a stuck "w" (man
        // rendered w<cmd>) rolls back to "." once, owner_prefixes too.
        let mut cfg = placeholder_config();
        cfg.command_prefix = "w".into();
        for key in ["prefix_base_v3", "prefix_base_v4", "prefix_base_v5"] {
            cfg.extra.insert(key.into(), serde_json::json!(true));
        }
        cfg.extra.insert("owner_prefixes".into(),
            serde_json::json!({"111": "w", "222": "!"}));
        assert!(migrate_prefix_base(&mut cfg));
        assert_eq!(cfg.command_prefix, ".");
        assert_eq!(cfg.extra["owner_prefixes"]["111"], "w");
        assert_eq!(cfg.extra["owner_prefixes"]["222"], "!");
        // ...and an explicit .setprefix w after v7 then persists.
        cfg.command_prefix = "w".into();
        assert!(!migrate_prefix_base(&mut cfg));
        assert_eq!(cfg.command_prefix, "w");
        // v7: global w rolls back, sudo personal w survives.
        let mut cfg = placeholder_config();
        cfg.command_prefix = "w".into();
        for key in ["prefix_base_v3", "prefix_base_v6"] {
            cfg.extra.insert(key.into(), serde_json::json!(true));
        }
        cfg.extra.insert("owner_prefixes".into(),
            serde_json::json!({"8659441667": "w"}));
        assert!(migrate_prefix_base(&mut cfg));
        assert_eq!(cfg.command_prefix, ".");
        assert_eq!(cfg.extra["owner_prefixes"]["8659441667"], "w");
        cfg.command_prefix = "w".into();
        assert!(!migrate_prefix_base(&mut cfg));
        assert_eq!(cfg.command_prefix, "w");
        // Other explicit prefix with only v3 done survives v6.
        let mut cfg = placeholder_config();
        cfg.command_prefix = "!".into();
        cfg.extra.insert("prefix_base_v3".into(), serde_json::json!(true));
        assert!(migrate_prefix_base(&mut cfg));
        assert_eq!(cfg.command_prefix, "!");
        // Pre-v3 stray prefix still resets to the "." base.
        let mut cfg = placeholder_config();
        cfg.command_prefix = "?".into();
        cfg.extra.insert("owner_prefixes".into(),
            serde_json::json!({"111": "?"}));
        assert!(migrate_prefix_base(&mut cfg));
        assert_eq!(cfg.command_prefix, ".");
        assert_eq!(cfg.extra["owner_prefixes"]["111"], ".");
    }

    #[test]
    fn b64_roundtrip() {
        for bytes in [&b""[..], b"a", b"ab", b"abc", b"hello world", &[0u8, 255, 1, 2]] {
            assert_eq!(b64_decode(&b64_encode(bytes)).unwrap(), bytes);
        }
    }

    #[test]
    fn premium_html_becomes_custom_emoji_for_premium() {
        let spec = spec_from_json(&serde_json::json!({
            "html": "<tg-emoji emoji-id=\"12345\">🔮</tg-emoji> hi",
            "raw_text": "🔮 hi",
            "parse_mode": "html",
        }), true, None);
        assert_eq!(spec.text, "🔮 hi");
        assert!(spec.entities.iter().any(|e| matches!(
            e,
            grammers_tl_types::enums::MessageEntity::CustomEmoji(t)
                if t.document_id == 12345 && t.offset == 0 && t.length == 2
        )));
    }

    #[test]
    fn premium_html_downgrades_without_premium() {
        let spec = spec_from_json(&serde_json::json!({
            "html": "<a href=\"tg://emoji?id=12345\">🔮</a> hi",
            "raw_text": "🔮 hi",
            "parse_mode": "html",
        }), false, None);
        assert!(spec.entities.iter().any(|e| matches!(
            e,
            grammers_tl_types::enums::MessageEntity::TextUrl(t)
                if t.url == "tg://emoji?id=12345"
        )));
        assert!(!spec.entities.iter().any(|e| matches!(
            e, grammers_tl_types::enums::MessageEntity::CustomEmoji(_)
        )));
    }

    #[test]
    fn form_fallback_html_never_raw() {
        // Man/cfg plain fallback shape from the device screenshot:
        // href premium, blockquote expandable, code, button rows.
        let html = inline::rich_html_to_plain_html(
            "<p><a href=\"tg://emoji?id=5332762073388578651\">🎮</a>  \
             <tg-pill style=\"danger\">System modules</tg-pill>: <code>18</code> | <code>1</code></p>\n\
             <details><summary>System</summary>\n\
             <p>▫️ tester: <code>.ping</code>, <code>.logs</code> (+2)</p>\n</details>")
            + "\n\n[ ❌ Close ]";
        let spec = spec_from_json(&serde_json::json!({
            "html": html, "raw_text": html, "parse_mode": "html",
        }), false, None);
        assert!(!spec.text.contains('<'), "{}", spec.text);
        assert!(spec.text.contains("System modules: 18 | 1"), "{}", spec.text);
        assert!(spec.text.contains("tester: .ping"), "{}", spec.text);
        assert!(!spec.entities.is_empty());
    }

    #[test]
    fn spec_parse_modes_and_reply() {
        let md = spec_from_json(&serde_json::json!({
            "raw_text": "**bold**",
            "html": "**bold**",
            "parse_mode": "markdown",
            "reply_to": {"msg_id": 7, "top_id": 3, "quote": "q", "quote_offset": 1},
            "silent": true,
            "link_preview": false,
        }), true, None);
        assert_eq!(md.text, "bold");
        assert!(md.silent);
        assert!(!md.link_preview);
        let reply = md.reply.expect("reply");
        assert_eq!(reply.msg_id, Some(7));
        assert_eq!(reply.top_id, Some(3));
        assert_eq!(reply.quote.as_deref(), Some("q"));
        assert!(reply.needs_raw());

        let plain = spec_from_json(&serde_json::json!({
            "raw_text": "<b>not bold</b>",
            "parse_mode": "none",
            "entities": [{"type": "bold", "offset": 0, "length": 3}],
        }), true, None);
        assert_eq!(plain.text, "<b>not bold</b>");
        assert_eq!(plain.entities.len(), 1);
    }

    #[test]
    fn entity_json_roundtrip() {
        let entities = entities_from_json(&serde_json::json!([
            {"type": "bold", "offset": 0, "length": 2},
            {"type": "custom_emoji", "offset": 3, "length": 2, "document_id": 99},
            {"type": "text_url", "offset": 6, "length": 4, "url": "https://example.com"},
            {"type": "nonsense", "offset": 0, "length": 1},
        ]));
        assert_eq!(entities.len(), 3);
        let json = entity_json(&entities[1]);
        assert_eq!(json["type"], "custom_emoji");
        assert_eq!(json["document_id"], 99);
    }

    #[test]
    fn allow_from_form_variants() {
        assert!(allow_from_form(&serde_json::json!({"allow_user": "all"}), 1).allows(999));
        assert!(allow_from_form(&serde_json::json!({"allow_user": [5, 6]}), 1).allows(6));
        assert!(!allow_from_form(&serde_json::json!({"allow_user": [5]}), 1).allows(6));
        assert!(allow_from_form(&serde_json::json!({}), 1).allows(1));
        assert!(!allow_from_form(&serde_json::json!({}), 1).allows(2));
    }

    #[test]
    fn chosen_query_split() {
        assert_eq!(
            split_chosen_query("temp123 hello world", "temp123"),
            ("temp123".to_string(), "hello world".to_string())
        );
        assert_eq!(
            split_chosen_query("hello", "temp123"),
            ("hello".to_string(), "".to_string())
        );
    }

    #[test]
    fn media_attributes_synthesis() {
        let attrs = build_attributes(&serde_json::json!({
            "duration": 3.5, "width": 640, "height": 480,
        }), "video", "clip.mp4");
        assert!(attrs.iter().any(|a| matches!(
            a, grammers_tl_types::enums::DocumentAttribute::Video(t)
                if t.w == 640 && t.h == 480 && t.supports_streaming
        )));
        assert!(attrs.iter().any(|a| matches!(
            a, grammers_tl_types::enums::DocumentAttribute::Filename(t)
                if t.file_name == "clip.mp4"
        )));
        assert_eq!(guess_mime("voice.ogg", "voice"), "audio/ogg");
        assert!(is_image_name("photo.JPG"));
    }

    #[test]
    fn term_args_parse() {
        assert_eq!(parse_term_args("ls -la", false),
            ("1".into(), false, false, "ls -la".into()));
        assert_eq!(parse_term_args("@work -q -b sleep 5", true),
            ("work".into(), true, true, "sleep 5".into()));
        // -b without the background config is part of the command.
        assert_eq!(parse_term_args("-b sleep 5", false),
            ("1".into(), false, false, "-b sleep 5".into()));
        // A bare flag is the command, not a flag with empty command.
        assert_eq!(parse_term_args("-b", true),
            ("1".into(), false, false, "-b".into()));
        assert_eq!(parse_term_args("@2", false),
            ("2".into(), false, false, "".into()));
    }

    #[test]
    fn term_hex_roundtrip_and_ansi() {
        assert_eq!(term_unhex(&term_hex("work-1_слот")).as_deref(),
            Some("work-1_слот"));
        assert_eq!(term_unhex("zz"), None);
        assert_eq!(strip_ansi("\u{1b}[31mred\u{1b}[0m\r\n"), "red\n");
        assert_eq!(tail_chars("abcdef", 3), "def");
        assert_eq!(tail_chars("ab", 3), "ab");
    }

    #[test]
    fn sec_category_apply_keeps_manual_rules() {
        let mut cfg = json!({
            "personal_rules": {"42": [
                {"type": "command", "target": "userbot:ping", "allow": "all"}
            ]}
        });
        sec_apply_category(&mut cfg, 42, "terminal", true, &[], &[]);
        assert_eq!(sec_state(&cfg, 42, "terminal"), true);
        let rules = cfg["personal_rules"]["42"].as_array().unwrap();
        assert!(rules.iter().any(|r| r["target"] == "userbot:t"
            && r["sec_access"] == "terminal"));
        assert!(rules.iter().any(|r| r["target"] == "userbot:ping"));
        sec_apply_category(&mut cfg, 42, "terminal", false, &[], &[]);
        assert_eq!(sec_state(&cfg, 42, "terminal"), false);
        let rules = cfg["personal_rules"]["42"].as_array().unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0]["target"], "userbot:ping");
        // aliases default on, others off
        assert!(sec_state(&json!({}), 1, "aliases"));
        assert!(!sec_state(&json!({}), 1, "eval"));
        // modules/inline categories enumerate, never wildcard
        let mut cfg2 = json!({});
        sec_apply_category(&mut cfg2, 7, "modules", true,
            &["ping".to_string(), "mymod".to_string()], &[]);
        sec_apply_category(&mut cfg2, 7, "inline", true,
            &[], &["search".to_string()]);
        let rules = cfg2["personal_rules"]["7"].as_array().unwrap();
        let targets: Vec<&str> = rules.iter()
            .filter_map(|r| r["target"].as_str()).collect();
        assert_eq!(targets, ["userbot:ping", "userbot:mymod", "inline:search"]);
    }

    #[test]
    fn installation_screens() {
        let (text, kb) = installation_screen("inst_cat", "ru", 1, false).unwrap();
        assert!(text.contains("installation"));
        assert!(!kb.is_empty());
        assert!(installation_screen("inst_phone", "en", 1, false).is_some());
        let (guide, _) = installation_screen("inst_termux", "ru", 1, false).unwrap();
        assert!(guide.contains("emilyyessheis/RCUB/releases"));
        assert!(guide.contains("t.me/+kwehq1TcgnVhZjcy"));
        assert!(!guide.contains("MCUB-fork"));
        for plat in ["inst_arch", "inst_debian"] {
            let (guide, _) = installation_screen(plat, "en", 1, false).unwrap();
            assert!(guide.contains("git clone https://github.com/emilyyessheis/RCUB.git"), "{plat}: {guide}");
            assert!(!guide.contains("MCUB-fork"), "{plat}: {guide}");
        }
        let (guide, _) = installation_screen("inst_docker", "en", 1, false).unwrap();
        assert!(guide.contains("docker compose pull"), "{guide}");
        assert!(guide.contains("compose.yaml"), "{guide}");
        let (guide, _) = installation_screen("inst_linux_x64", "en", 1, false).unwrap();
        assert!(guide.contains("RCUB-linux-x86_64.tar.gz"), "{guide}");
        assert!(installation_screen("inst_nope", "ru", 1, false).is_none());
    }

    #[test]
    fn repo_list_parse_and_log_bare() {
        let list = parse_repo_list("# comment\nFoo.py\nbar ; note\n\nFoo\nbaz.py # x\n");
        assert_eq!(list, vec!["Foo", "bar", "baz"]);
        assert_eq!(log_chat_bare(-12345), (12345, false));
        assert_eq!(log_chat_bare(-1001234567890), (1234567890, true));
    }

    #[test]
    fn py_cards() {
        let card = py_card("print(1)", "1\n", "2", true, 1.5, "ru");
        assert!(card.contains("Вывод print():"));
        assert!(card.contains("Программа вернула:"));
        assert!(card.contains("1.5мс"));
        // HTML return value (r.html_text) renders formatted in
        // the plain card; ordinary text stays escaped in <code>.
        let card = py_card("r.html_text", "", "<b>hi</b> &amp; bye",
                           true, 1.5, "en");
        assert!(card.contains(
            "<blockquote expandable><b>hi</b> &amp; bye</blockquote>"),
            "{card}");
        assert!(!card.contains("&lt;b&gt;"), "{card}");
        let card = py_card("x", "a < b\n", "", false, 1.5, "en");
        assert!(card.contains("<code>a &lt; b</code>"), "{card}");
        let err = py_error_card("x", "Traceback (most recent call last):\n  File \"<eval>\"\nNameError: x", 2.0, "en");
        assert!(err.contains("Error:"));
        assert!(err.contains("NameError: x"));
    }

    #[test]
    fn raw_update_events() {
        use grammers_tl_types::{enums::Update as U, types as t};
        assert_eq!(channel_dialog_id(1234567890), -1001234567890);
        let typing = U::UserTyping(t::UpdateUserTyping {
            user_id: 777,
            top_msg_id: None,
            action: grammers_tl_types::enums::SendMessageAction::SendMessageTypingAction,
        });
        let v = raw_update_json(&typing);
        assert_eq!(v["__type__"], "UpdateUserTyping");
        assert_eq!(v["chat_id"], 777);
        assert_eq!(v["typing"], true);
        assert_eq!(raw_event_type(&typing), "userupdate");
        let read = U::ReadChannelInbox(t::UpdateReadChannelInbox {
            folder_id: None,
            channel_id: 999,
            max_id: 42,
            still_unread_count: 3,
            pts: 10,
        });
        let v = raw_update_json(&read);
        assert_eq!(v["__type__"], "UpdateReadChannelInbox");
        assert_eq!(v["chat_id"], -1000000000999i64);
        assert_eq!(v["max_id"], 42);
        assert_eq!(v["inbox"], true);
        assert_eq!(raw_event_type(&read), "messageread");
        let unit = raw_update_json(&U::SavedGifs);
        assert_eq!(unit["__type__"], "UpdateSavedGifs");
        assert_eq!(raw_event_type(&U::SavedGifs), "raw");
    }
    #[test]
    fn raw_second_wave_decoders() {
        // Notify settings: old per-platform sound fields collapse
        // into layer-233 sound/stories_sound.
        let settings = raw_notify_settings(Some(&json!({
            "__stub__": "InputPeerNotifySettings",
            "fields": {
                "show_previews": false, "silent": true,
                "mute_until": 1893456000,
                "ios_sound": {"__stub__": "NotificationSoundNone",
                              "fields": {}},
                "stories_muted": true,
            },
        })));
        let grammers_tl_types::enums::InputPeerNotifySettings::Settings(settings) =
            settings;
        assert_eq!(settings.show_previews, Some(false));
        assert_eq!(settings.silent, Some(true));
        assert_eq!(settings.mute_until, Some(1893456000));
        assert!(matches!(
            settings.sound,
            Some(grammers_tl_types::enums::NotificationSound::None)
        ));
        assert_eq!(settings.stories_muted, Some(true));

        // InputMedia stubs: webpage / external / document by id+hash.
        let webpage = json!({
            "__stub__": "InputMediaWebPage",
            "fields": {"url": "https://example.com", "optional": true},
        });
        assert_eq!(raw_stub(Some(&webpage)), Some("InputMediaWebPage"));
        assert_eq!(
            raw_field_str_opt(Some(&webpage), "url"),
            Some("https://example.com")
        );
        let document = raw_input_document(Some(&json!({
            "__stub__": "InputDocument",
            "fields": {"id": 42, "access_hash": 7,
                       "file_reference": {"__bytes_b64__": "AQI="}},
        })));
        match document {
            grammers_tl_types::enums::InputDocument::Document(d) => {
                assert_eq!(d.id, 42);
                assert_eq!(d.access_hash, 7);
                assert_eq!(d.file_reference, vec![1, 2]);
            }
            _ => panic!("expected InputDocument::Document"),
        }
        let photo = raw_input_photo(Some(&json!({
            "__media__": {"kind": "photo", "id": 9, "access_hash": 3,
                          "file_reference": "Aw=="},
        })));
        match photo {
            grammers_tl_types::enums::InputPhoto::Photo(p) => {
                assert_eq!(p.id, 9);
                assert_eq!(p.file_reference, vec![3]);
            }
            _ => panic!("expected InputPhoto::Photo"),
        }

        // Entities from sidecar _MessageEntity dicts.
        let entities = raw_entities(Some(&json!([
            {"__stub__": "MessageEntityBold",
             "fields": {"type": "bold", "offset": 0, "length": 4}},
            {"__stub__": "MessageEntityCustomEmoji",
             "fields": {"type": "custom_emoji", "offset": 5,
                        "length": 2, "document_id": 123}},
        ])))
        .unwrap();
        assert_eq!(entities.len(), 2);
        assert!(matches!(
            entities[0],
            grammers_tl_types::enums::MessageEntity::Bold(_)
        ));
        assert!(matches!(
            entities[1],
            grammers_tl_types::enums::MessageEntity::CustomEmoji(_)
        ));

        // ReplyInlineMarkup stub -> TL markup; unknown button fails.
        let markup = raw_reply_markup(Some(&json!({
            "__stub__": "ReplyInlineMarkup",
            "fields": {"rows": [
                {"__stub__": "KeyboardButtonRow", "fields": {"buttons": [
                    {"__stub__": "KeyboardButtonCallback",
                     "fields": {"text": "OK",
                                "data": {"__bytes_b64__": "aGk="}}},
                    {"__stub__": "KeyboardButtonUrl",
                     "fields": {"text": "Site",
                                "url": "https://example.com"}},
                ]}},
            ]},
        })))
        .unwrap()
        .unwrap();
        match markup {
            grammers_tl_types::enums::ReplyMarkup::ReplyInlineMarkup(m) => {
                assert_eq!(m.rows.len(), 1);
            }
            _ => panic!("expected ReplyInlineMarkup"),
        }
        assert!(raw_reply_markup(Some(&json!({
            "rows": [[{"__stub__": "KeyboardButtonRequestPhone",
                       "fields": {"text": "Phone"}}]],
        })))
        .is_err());
        assert!(raw_reply_markup(None).unwrap().is_none());

        // Quick-reply shortcut + rich html stub.
        assert!(raw_quick_reply_shortcut(Some(&json!("hi"))).is_some());
        assert!(raw_quick_reply_shortcut(None).is_none());
        assert!(raw_rich_message(Some(&json!({
            "__stub__": "InputRichMessageHTML",
            "fields": {"html": "<p>hi</p>"},
        })))
        .unwrap()
        .is_some());
        assert!(raw_rich_message(Some(&json!({"blocks": []}))).is_err());
    }

    #[test]
    fn raw_second_wave_serializers() {
        let settings = notify_settings_json(
            &grammers_tl_types::enums::PeerNotifySettings::Settings(
                grammers_tl_types::types::PeerNotifySettings {
                    show_previews: Some(true),
                    silent: Some(false),
                    mute_until: Some(0),
                    ios_sound: Some(
                        grammers_tl_types::enums::NotificationSound::Default,
                    ),
                    android_sound: None,
                    other_sound: None,
                    stories_muted: None,
                    stories_hide_sender: None,
                    stories_ios_sound: None,
                    stories_android_sound: None,
                    stories_other_sound: None,
                },
            ),
        );
        assert_eq!(settings["show_previews"], true);
        assert_eq!(settings["sound"]["__type__"], "NotificationSoundDefault");

        let invite = exported_invite_json(
            &grammers_tl_types::enums::ExportedChatInvite::ChatInviteExported(
                grammers_tl_types::types::ChatInviteExported {
                    revoked: false,
                    permanent: true,
                    request_needed: false,
                    link: "https://t.me/+abc".to_string(),
                    admin_id: 1,
                    date: 1700000000,
                    start_date: None,
                    expire_date: None,
                    usage_limit: None,
                    usage: None,
                    requested: None,
                    title: None,
                    subscription_pricing: None,
                    subscription_expired: None,
                },
            ),
        );
        assert_eq!(invite["link"], "https://t.me/+abc");
        assert_eq!(invite["permanent"], true);
    }

    #[test]
    fn raw_table_anti_drift() {
        // Every sidecar _RAW_FIELDS entry must have a Rust arm
        // (RAW_SUPPORTED) or be explicitly second-wave
        // (RAW_UNSUPPORTED); the 76-vs-8 gap must not recur silently.
        let sidecar = pymodules::SIDECAR_PY;
        let start = sidecar.find("_RAW_FIELDS = {").expect("table");
        let end = sidecar[start..]
            .find("\n}\n")
            .map(|i| start + i)
            .expect("table end");
        let table = &sidecar[start..end];
        let mut entries: Vec<(String, String)> = Vec::new();
        for line in table.lines() {
            let line = line.trim_start();
            if !line.starts_with("(\"") || !line.contains("Request\"):") {
                continue;
            }
            let mut quoted = line.split('"').skip(1).step_by(2);
            if let (Some(namespace), Some(request)) =
                (quoted.next(), quoted.next())
            {
                entries.push((namespace.to_string(), request.to_string()));
            }
        }
        assert!(entries.len() >= 70, "parsed only {}", entries.len());
        for (namespace, request) in &entries {
            let key = (namespace.as_str(), request.as_str());
            assert!(
                RAW_SUPPORTED.contains(&key) || RAW_UNSUPPORTED.contains(&key),
                "{namespace}.{request} in _RAW_FIELDS but in neither \
                 RAW_SUPPORTED nor RAW_UNSUPPORTED"
            );
        }
        for key in RAW_SUPPORTED.iter().chain(RAW_UNSUPPORTED.iter()) {
            assert!(
                entries.iter().any(|(n, r)| n == key.0 && r == key.1),
                "{}.{} listed in Rust but missing from _RAW_FIELDS",
                key.0, key.1
            );
            assert!(
                !(RAW_SUPPORTED.contains(key) && RAW_UNSUPPORTED.contains(key)),
                "{}.{} in both lists", key.0, key.1
            );
        }
        assert_eq!(entries.len(), RAW_SUPPORTED.len() + RAW_UNSUPPORTED.len());
    }

    #[test]
    fn raw_peer_decoder_shapes() {
        // Entity with explicit hash (private channel).
        let peer = raw_peer_ref_value(&json!({
            "__entity__": -1001234567890i64, "access_hash": 777,
            "kind": "channel",
        })).unwrap();
        assert_eq!(peer.id.kind(), PeerKind::Channel);
        assert_eq!(peer.id.bare_id(), Some(1234567890));
        assert_eq!(peer.auth.hash(), 777);
        // InputChannel stub with fields: hash must survive.
        let peer = raw_peer_ref_value(&json!({
            "__stub__": "InputChannel",
            "fields": {"channel_id": 555, "access_hash": -42},
        })).unwrap();
        assert_eq!(peer.id.bare_id(), Some(555));
        assert_eq!(peer.auth.hash(), -42);
        // InputPeerUser as the sidecar serializes it.
        let peer = raw_peer_ref_value(&json!({
            "__entity__": 12345, "access_hash": 99, "kind": "user",
            "__stub__": "InputPeerUser",
        })).unwrap();
        assert_eq!(peer.id.kind(), PeerKind::User);
        assert_eq!(peer.auth.hash(), 99);
        // Bare int dialog id, small group, self, empty.
        let peer = raw_peer_ref_value(&json!(-1001234567890i64)).unwrap();
        assert_eq!(peer.id.kind(), PeerKind::Channel);
        let peer = raw_peer_ref_value(&json!({
            "__stub__": "InputPeerChat", "fields": {"chat_id": 321},
        })).unwrap();
        assert_eq!(peer.id.kind(), PeerKind::Chat);
        assert_eq!(peer.id.bare_id(), Some(321));
        let peer = raw_peer_ref_value(&json!({
            "__stub__": "InputUserSelf", "fields": {},
        })).unwrap();
        assert_eq!(peer.id, PeerId::self_user());
        assert!(raw_peer_ref_value(&json!({
            "__stub__": "InputChannelEmpty", "fields": {},
        })).is_none());
        assert!(raw_peer_ref_value(&Json::Null).is_none());
        // Username forms; invite links are not peers.
        assert_eq!(raw_username_value(&json!("@channelname")).as_deref(), Some("channelname"));
        assert_eq!(
            raw_username_value(&json!("https://t.me/channelname")).as_deref(),
            Some("channelname"));
        assert!(raw_username_value(&json!("https://t.me/+AbCdEf")).is_none());
        assert!(raw_username_value(&json!("@chan")).is_none());
    }

    #[test]
    fn raw_nested_decoders() {
        use grammers_tl_types::enums::{
            ChannelParticipantsFilter as F, ChatAdminRights as AR,
            ChatBannedRights as BR, InputStickerSet as S, Reaction as R,
        };
        let AR::Rights(rights) = raw_admin_rights(Some(&json!({
            "__stub__": "ChatAdminRights",
            "fields": {"ban_users": true, "manage_ranks": true},
        })));
        assert!(rights.ban_users && rights.manage_ranks && !rights.add_admins);
        let BR::Rights(rights) = raw_banned_rights(Some(&json!({
            "__stub__": "ChatBannedRights",
            "fields": {"view_messages": true, "until_date": 1893456000,
                       "send_reactions": true},
        })));
        assert!(rights.view_messages && rights.send_reactions);
        assert_eq!(rights.until_date, 1893456000);
        // Reactions: absent removes, stubs/strings/ids decode.
        assert!(raw_reactions(None).is_none());
        assert!(raw_reactions(Some(&Json::Null)).is_none());
        let reactions = raw_reactions(Some(&json!([
            "🔥",
            {"__stub__": "ReactionCustomEmoji",
             "fields": {"document_id": 42}},
            {"__stub__": "ReactionPaid", "fields": {}},
        ]))).unwrap();
        assert!(matches!(&reactions[0], R::Emoji(e) if e.emoticon == "🔥"));
        assert!(matches!(&reactions[1], R::CustomEmoji(e) if e.document_id == 42));
        assert!(matches!(&reactions[2], R::Paid));
        // Participants filter + stickerset + invite hash + bytes.
        assert!(matches!(
            raw_participants_filter(Some(&json!({
                "__stub__": "ChannelParticipantsAdmins", "fields": {}}))),
            F::ChannelParticipantsAdmins));
        assert!(matches!(
            raw_participants_filter(Some(&json!({
                "__stub__": "ChannelParticipantsSearch",
                "fields": {"q": "emi"}}))),
            F::ChannelParticipantsSearch(t) if t.q == "emi"));
        assert!(matches!(raw_participants_filter(None),
                         F::ChannelParticipantsRecent));
        assert!(matches!(
            raw_input_stickerset(Some(&json!({
                "__stub__": "InputStickerSetShortName",
                "fields": {"short_name": "pack"}}))).unwrap(),
            S::ShortName(t) if t.short_name == "pack"));
        assert!(matches!(
            raw_input_stickerset(Some(&json!("https://t.me/addstickers/pack2")))
                .unwrap(),
            S::ShortName(t) if t.short_name == "pack2"));
        assert!(matches!(
            raw_input_stickerset(Some(&json!({
                "__stub__": "InputStickerSetId",
                "fields": {"id": 7, "access_hash": 8}}))).unwrap(),
            S::Id(t) if t.id == 7 && t.access_hash == 8));
        let action = json!({"kwargs": {"hash": "https://t.me/+AbC123"}});
        assert_eq!(raw_invite_hash(&action), "AbC123");
        let action = json!({"kwargs": {"hash": "joinchat/XyZ"}});
        assert_eq!(raw_invite_hash(&action), "XyZ");
        assert_eq!(
            raw_bytes_value(Some(&json!({"__bytes_b64__": "aGk="}))).unwrap(),
            b"hi");
        assert_eq!(raw_int_list(Some(&json!([1, 2, 3]))), vec![1, 2, 3]);
        assert_eq!(raw_int_list(Some(&json!(5))), vec![5]);
        // Namespace: exact field wins, module path is the fallback.
        assert_eq!(raw_namespace(&json!({
            "namespace": "bots",
            "module": "telethon.tl.functions.channels"})), "bots");
        assert_eq!(raw_namespace(&json!({
            "module": "herokutl.tl.functions.messages"})), "messages");
    }

    #[test]
    fn raw_serializers() {
        use grammers_tl_types::{enums as e, types as t};
        let affected = raw_affected_history_json(
            e::messages::AffectedHistory::History(t::messages::AffectedHistory {
                pts: 10, pts_count: 2, offset: 3,
            }));
        assert_eq!(affected["pts"], 10);
        assert_eq!(affected["offset"], 3);
        let participant = raw_participant_json(&e::ChannelParticipant::Admin(
            t::ChannelParticipantAdmin {
                can_edit: true,
                is_self: false,
                user_id: 42,
                inviter_id: Some(1),
                promoted_by: 1,
                date: 100,
                admin_rights: e::ChatAdminRights::Rights(t::ChatAdminRights {
                    change_info: false, post_messages: true,
                    edit_messages: false, delete_messages: true,
                    ban_users: true, invite_users: false,
                    pin_messages: false, add_admins: false,
                    anonymous: false, manage_call: false, other: false,
                    manage_topics: false, post_stories: false,
                    edit_stories: false, delete_stories: false,
                    manage_direct_messages: false, manage_ranks: true,
                    manage_linked_peers: false,
                    manage_welcome_messages: false,
                }),
                rank: Some("mod".into()),
            }));
        assert_eq!(participant["type"], "admin");
        assert_eq!(participant["admin_rights"]["ban_users"], true);
        assert_eq!(participant["admin_rights"]["manage_ranks"], true);
        // Message + updates envelope keep text/chat/sender.
        let message = e::Message::Message(t::Message {
            out: false, mentioned: false, media_unread: false,
            silent: false, post: false, from_scheduled: false,
            legacy: false, edit_hide: false, pinned: false,
            noforwards: false, invert_media: false, offline: false,
            video_processing_pending: false,
            paid_suggested_post_stars: false,
            paid_suggested_post_ton: false,
            id: 7,
            from_id: Some(e::Peer::User(t::PeerUser { user_id: 42 })),
            from_boosts_applied: None, from_rank: None,
            peer_id: e::Peer::Channel(t::PeerChannel { channel_id: 999 }),
            saved_peer_id: None, fwd_from: None, via_bot_id: None,
            via_business_bot_id: None, guestchat_via_from: None,
            reply_to: None, date: 1000, message: "hi".into(),
            media: None, reply_markup: None, entities: None,
            views: Some(5), forwards: None, replies: None,
            edit_date: None, post_author: None, grouped_id: None,
            reactions: None, restriction_reason: None,
            ttl_period: None, quick_reply_shortcut_id: None,
            effect: None, factcheck: None,
            report_delivery_until_date: None, paid_message_stars: None,
            suggested_post: None, schedule_repeat_period: None,
            summary_from_language: None, rich_message: None,
        });
        let json = raw_message_json(&message);
        assert_eq!(json["id"], 7);
        assert_eq!(json["chat_id"], -1000000000999i64);
        assert_eq!(json["sender_id"], 42);
        assert_eq!(json["text"], "hi");
        let (chats, users, messages) = raw_updates_parts(e::Updates::Updates(
            t::Updates {
                updates: vec![e::Update::NewMessage(t::UpdateNewMessage {
                    message, pts: 1, pts_count: 1,
                })],
                users: Vec::new(),
                chats: Vec::new(),
                date: 1000,
                seq: 1,
            }));
        assert!(chats.is_empty() && users.is_empty());
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["text"], "hi");
    }
}

