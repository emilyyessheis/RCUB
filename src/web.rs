// SPDX-License-Identifier: MIT
// author: @buthot
//
// RCUB web panel — Rust port of MCUB-fork (testing) `core/web/`
// (app.py, routes.py, auth.py, plugin_manager.py,
//  plugins/api_extender, plugins/telegram_api, static/, templates/).
// Design, route names, JSON shapes and error codes follow the original;
// the transport is a hand-written HTTP/1.1 server on tokio::TcpListener
// (no web framework), dependencies are only tokio + serde + serde_json.
//
// Integration (main.rs) — wizard BEFORE auth, like the original
// kernel_lifecycle.run_panel (panel on by default, --no-web /
// MCUB_NO_WEB=1 disables it):
//     mod web;
//     if !web::web_disabled() && web::needs_setup() {
//         // Blocks until /api/setup/complete moved the setup session
//         // onto rcub.session and config.json is written; the panel
//         // itself keeps running in the background afterwards.
//         let panel = web::run_setup_wizard_until_complete(
//             web::default_web_addr(), None).await?;
//         // ... reload config, create the main client, then optionally
//         // web::set_telegram_client(client.clone()) so telegram_api
//         // reuses the main SenderPool instead of opening a second one
//         // on the same session file. `panel` may also be aborted and
//         // replaced with run_web_panel(addr, token) after auth.
//     } else if !web::web_disabled() {
//         tokio::spawn(web::run_web_panel(
//             web::default_web_addr(), cfg.web_panel_token.clone()));
//     }
//
// needs_setup() is true when config.json is missing/invalid (or still
// holds the placeholder example), MCUB_API_ID/HASH/PHONE env creds do
// not complete it, or the session file is missing. The setup routes
// are public exactly in that state (or when start_setup_wizard forced
// it), even if a web_panel_token is configured.
//
// The panel owns a grammers client over the same rcub.session (created
// lazily, cached): setup-wizard login (code / QR / 2FA, temp session
// renamed onto rcub.session on completion, like routes.py) and the
// telegram_api endpoints perform real MTProto calls. When config/session
// is missing or unauthorized they answer the original's
// 503 CLIENT_UNAVAILABLE. Author: @buthot.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_EXT_PREFIX: &str = "/api/ext";
const MAX_HEAD_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEADERS: usize = 128;
const MAX_LOG_ENTRIES: usize = 1000;
const COOKIE_NAME: &str = "mcub_token";

/// Error codes, mirroring `ErrorCode` in plugins/api_extender and the
/// string codes used by plugins/telegram_api.
pub mod error_code {
    pub const BAD_REQUEST: &str = "BAD_REQUEST";
    pub const UNAUTHORIZED: &str = "UNAUTHORIZED";
    pub const NOT_FOUND: &str = "NOT_FOUND";
    pub const METHOD_NOT_ALLOWED: &str = "METHOD_NOT_ALLOWED";
    pub const KERNEL_UNAVAILABLE: &str = "KERNEL_UNAVAILABLE";
    pub const CLIENT_UNAVAILABLE: &str = "CLIENT_UNAVAILABLE";
    pub const INVALID_JSON: &str = "INVALID_JSON";
    pub const INVALID_FIELD: &str = "INVALID_FIELD";
    pub const MISSING_FIELD: &str = "MISSING_FIELD";
    pub const COMMAND_NOT_FOUND: &str = "COMMAND_NOT_FOUND";
    pub const ALIAS_NOT_FOUND: &str = "ALIAS_NOT_FOUND";
    pub const CONFIG_KEY_NOT_FOUND: &str = "CONFIG_KEY_NOT_FOUND";
    pub const CONFIG_KEY_FORBIDDEN: &str = "CONFIG_KEY_FORBIDDEN";
    pub const CONFIG_UNAVAILABLE: &str = "CONFIG_UNAVAILABLE";
    pub const PAYLOAD_TOO_LARGE: &str = "PAYLOAD_TOO_LARGE";
    pub const INTERNAL: &str = "INTERNAL_ERROR";
}

/// Config keys the api_extender refuses to write (original blacklist,
/// extended with the token-bearing keys of config.example.json).
const FORBIDDEN_CONFIG_KEYS: &[&str] = &[
    "api_id", "api_hash", "phone", "password", "token", "secret", "key",
    "db_password", "database_url", "web_panel_token", "web_panel_token_hash",
    "inline_bot_token", "test_bot_token",
];

fn is_forbidden_config_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    FORBIDDEN_CONFIG_KEYS.contains(&k.as_str())
        || k.contains("password") || k.contains("secret") || k.ends_with("_token")
        || k.contains("api_key") || k.contains("apikey") || k.ends_with("_key")
        || k.contains("credential") || k.contains("private")
}

fn is_secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    is_forbidden_config_key(&k) || k == "api_hash" || k.contains("hash") && k != "web_panel_token_hash"
        || k == "phone"
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn fmt_uptime(secs: u64) -> String {
    format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

/// Mask a sensitive value the way routes.py `_redact` does.
pub fn redact(value: &str, visible: usize) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.is_empty() { return "<empty>".into(); }
    if chars.len() <= visible * 2 { return "*".repeat(chars.len()); }
    let head: String = chars[..visible].iter().collect();
    let tail: String = chars[chars.len() - visible..].iter().collect();
    format!("{head}***{tail}")
}

// ---------------------------------------------------------------------------
// SHA-256 (auth.py hash_token = hashlib.sha256(token).hexdigest(); no sha2
// dependency is allowed, so the compression function lives here).
// ---------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 { msg.push(0); }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(SHA256_K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(t1);
            d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        for (hi, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *hi = hi.wrapping_add(v);
        }
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

/// auth.py `hash_token`.
pub fn hash_token(token: &str) -> String { sha256_hex(token.as_bytes()) }

/// secrets.compare_digest equivalent.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = (a.len() ^ b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

/// auth.py `generate_token` (secrets.token_urlsafe(32) shape: base64url,
/// no padding). Entropy from /dev/urandom, time/pid xorshift as fallback.
pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    let filled = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| { use std::io::Read; f.read_exact(&mut bytes) })
        .is_ok();
    if !filled {
        let mut x = (now_unix() ^ ((std::process::id() as u64) << 32) ^ 0x9e3779b97f4a7c15) | 1;
        for b in bytes.iter_mut() {
            x ^= x << 13; x ^= x >> 7; x ^= x << 17;
            *b = (x >> 32) as u8;
        }
    }
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(43);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |acc, &b| (acc << 8) | b as u32)
            << (8 * (3 - chunk.len()));
        for i in 0..chunk.len() + 1 {
            out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// HTTP types
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub method: String,
    /// Percent-decoded path without the query string.
    pub path: String,
    pub query: Vec<(String, String)>,
    /// Header names stored lower-cased.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// `{name}` captures filled by the api_extender registry.
    pub params: HashMap<String, String>,
    pub http11: bool,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_str())
    }
    pub fn query_get(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
    pub fn cookie(&self, name: &str) -> Option<String> {
        let raw = self.header("cookie")?;
        for part in raw.split(';') {
            if let Some((n, v)) = part.trim().split_once('=') {
                if n.trim() == name { return Some(percent_decode(v.trim(), false)); }
            }
        }
        None
    }
    pub fn json(&self) -> Result<Value, serde_json::Error> {
        if self.body.is_empty() { return Ok(json!({})); }
        serde_json::from_slice(&self.body)
    }
    fn keep_alive(&self) -> bool {
        match self.header("connection").map(|v| v.to_ascii_lowercase()) {
            Some(v) if v.contains("close") => false,
            Some(v) if v.contains("keep-alive") => true,
            _ => self.http11,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Response {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

impl Response {
    pub fn new(status: u16, content_type: &str, body: Vec<u8>) -> Self {
        Response { status, content_type: content_type.into(), body, headers: Vec::new() }
    }
    pub fn json(status: u16, value: &Value) -> Self {
        Self::new(status, "application/json; charset=utf-8",
                  serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec()))
    }
    pub fn html(body: &str) -> Self {
        Self::new(200, "text/html; charset=utf-8", body.as_bytes().to_vec())
    }
    pub fn text(status: u16, body: &str) -> Self {
        Self::new(status, "text/plain; charset=utf-8", body.as_bytes().to_vec())
    }
    /// api_extender / telegram_api `_json_success`.
    pub fn success(data: Value, meta: Option<Value>) -> Self {
        let mut obj = Map::new();
        obj.insert("data".into(), data);
        if let Some(meta) = meta { obj.insert("meta".into(), meta); }
        Self::json(200, &Value::Object(obj))
    }
    /// api_extender / telegram_api `_json_error`.
    pub fn api_error(status: u16, code: &str, message: &str) -> Self {
        Self::json(status, &json!({"error": {"code": code, "message": message}}))
    }
    pub fn api_error_details(status: u16, code: &str, message: &str, details: Value) -> Self {
        Self::json(status, &json!({"error": {"code": code, "message": message, "details": details}}))
    }
    /// routes.py `_err` shape: flat `{"error": "msg"}`.
    pub fn legacy_error(status: u16, message: &str) -> Self {
        Self::json(status, &json!({"error": message}))
    }
    pub fn with_header(mut self, name: &str, value: String) -> Self {
        self.headers.push((name.into(), value));
        self
    }
    fn serialize(&self, keep_alive: bool, head_only: bool) -> Vec<u8> {
        let reason = match self.status {
            200 => "OK", 201 => "Created", 204 => "No Content", 302 => "Found",
            304 => "Not Modified", 400 => "Bad Request", 401 => "Unauthorized",
            403 => "Forbidden", 404 => "Not Found", 405 => "Method Not Allowed",
            409 => "Conflict", 413 => "Payload Too Large", 431 => "Request Header Fields Too Large",
            500 => "Internal Server Error", 501 => "Not Implemented",
            503 => "Service Unavailable", _ => "Status",
        };
        let mut out = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: {}\r\nServer: RCUB\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\n",
            self.status, reason, self.content_type, self.body.len(),
            if keep_alive { "keep-alive" } else { "close" },
        ).into_bytes();
        for (name, value) in &self.headers {
            out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
        }
        out.extend_from_slice(b"\r\n");
        if !head_only { out.extend_from_slice(&self.body); }
        out
    }
}

pub fn percent_decode(s: &str, plus_as_space: bool) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| (b as char).to_digit(16).map(|v| v as u8);
                match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    (Some(hi), Some(lo)) => { out.push(hi * 16 + lo); i += 3; }
                    _ => { out.push(bytes[i]); i += 1; }
                }
            }
            b'+' if plus_as_space => { out.push(b' '); i += 1; }
            b => { out.push(b); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_query(qs: &str) -> Vec<(String, String)> {
    qs.split('&').filter(|p| !p.is_empty()).map(|pair| {
        match pair.split_once('=') {
            Some((n, v)) => (percent_decode(n, true), percent_decode(v, true)),
            None => (percent_decode(pair, true), String::new()),
        }
    }).collect()
}

#[derive(Debug, PartialEq)]
pub enum ParseError {
    Incomplete,
    BadRequest(&'static str),
    HeadTooLarge,
    BodyTooLarge,
}

/// Parse a request head (request line + headers). Returns the request with
/// an empty body plus the head length in bytes, or `Incomplete` when more
/// bytes are needed. Body framing is resolved by `read_request`.
pub fn parse_request_head(buf: &[u8]) -> Result<(Request, usize), ParseError> {
    let head_end = find_head_end(buf).ok_or(
        if buf.len() > MAX_HEAD_BYTES { ParseError::HeadTooLarge } else { ParseError::Incomplete })?;
    let head = std::str::from_utf8(&buf[..head_end])
        .map_err(|_| ParseError::BadRequest("head is not utf-8"))?;
    let mut lines = head.lines();
    let request_line = lines.next().ok_or(ParseError::BadRequest("empty request"))?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().ok_or(ParseError::BadRequest("no method"))?.to_ascii_uppercase();
    let target = parts.next().ok_or(ParseError::BadRequest("no target"))?;
    let version = parts.next().unwrap_or("HTTP/1.1");
    if !method.chars().all(|c| c.is_ascii_uppercase()) || method.len() > 16 {
        return Err(ParseError::BadRequest("bad method"));
    }
    if !target.starts_with('/') {
        return Err(ParseError::BadRequest("only origin-form targets are supported"));
    }
    let (raw_path, raw_query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() { continue; }
        let (name, value) = line.split_once(':')
            .ok_or(ParseError::BadRequest("bad header line"))?;
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        if headers.len() > MAX_HEADERS { return Err(ParseError::HeadTooLarge); }
    }
    Ok((Request {
        method,
        path: percent_decode(raw_path, false),
        query: parse_query(raw_query),
        headers,
        body: Vec::new(),
        params: HashMap::new(),
        http11: version != "HTTP/1.0",
    }, head_end))
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
        .or_else(|| buf.windows(2).position(|w| w == b"\n\n").map(|p| p + 2))
}

/// Decode a `Transfer-Encoding: chunked` body. `Incomplete` = need more.
pub fn decode_chunked(buf: &[u8]) -> Result<(Vec<u8>, usize), ParseError> {
    let mut body = Vec::new();
    let mut pos = 0;
    loop {
        let line_end = buf[pos..].windows(2).position(|w| w == b"\r\n")
            .map(|p| pos + p).ok_or(ParseError::Incomplete)?;
        let size_str = std::str::from_utf8(&buf[pos..line_end])
            .map_err(|_| ParseError::BadRequest("bad chunk size"))?;
        let size = usize::from_str_radix(size_str.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| ParseError::BadRequest("bad chunk size"))?;
        let data_start = line_end + 2;
        if size == 0 {
            // Optional trailers end with an empty line.
            if buf.len() < data_start + 2 { return Err(ParseError::Incomplete); }
            if &buf[data_start..data_start + 2] == b"\r\n" {
                return Ok((body, data_start + 2));
            }
            let end = buf[data_start..].windows(4).position(|w| w == b"\r\n\r\n")
                .map(|p| data_start + p + 4).ok_or(ParseError::Incomplete)?;
            return Ok((body, end));
        }
        if body.len() + size > MAX_BODY_BYTES { return Err(ParseError::BodyTooLarge); }
        if buf.len() < data_start + size + 2 { return Err(ParseError::Incomplete); }
        body.extend_from_slice(&buf[data_start..data_start + size]);
        pos = data_start + size + 2; // skip trailing CRLF
    }
}

// ---------------------------------------------------------------------------
// Auth (auth.py AuthMiddleware + Bearer/cookie/query transports)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Auth {
    pub token_hash: Option<String>,
}

impl Auth {
    pub fn from_token(token: Option<&str>) -> Self {
        Auth { token_hash: token.filter(|t| !t.is_empty()).map(hash_token) }
    }
    pub fn from_hash(hash: Option<String>) -> Self {
        Auth { token_hash: hash.filter(|h| !h.is_empty()) }
    }
    pub fn enabled(&self) -> bool { self.token_hash.is_some() }
    pub fn check_token(&self, token: &str) -> bool {
        match &self.token_hash {
            Some(hash) => constant_time_eq(&hash_token(token), hash),
            None => true,
        }
    }
    pub fn check_request(&self, req: &Request) -> bool {
        if !self.enabled() { return true; }
        extract_token(req).map(|t| self.check_token(&t)).unwrap_or(false)
    }
}

/// Token transports: `Authorization: Bearer <t>` (original), then the
/// `mcub_token` cookie (set by /api/auth/login or a valid ?token=), then
/// `?token=` / `?access_token=` for browser entry links.
pub fn extract_token(req: &Request) -> Option<String> {
    if let Some(header) = req.header("authorization") {
        if let Some(token) = header.strip_prefix("Bearer ").or_else(|| header.strip_prefix("bearer ")) {
            let token = token.trim();
            if !token.is_empty() { return Some(token.to_string()); }
        }
    }
    if let Some(token) = req.cookie(COOKIE_NAME) {
        if !token.is_empty() { return Some(token); }
    }
    req.query_get("token").or_else(|| req.query_get("access_token"))
        .filter(|t| !t.is_empty()).map(|t| t.to_string())
}

/// auth.py PUBLIC_PATHS + PUBLIC_API_PATHS (the latter only in setup mode,
/// i.e. while config.json has no api_id/api_hash/phone yet).
fn is_public_path(path: &str, setup_mode: bool) -> bool {
    if path == "/" || path == "/bot" || path.starts_with("/static/") || path == "/static" {
        return true;
    }
    if path == "/api/auth/login" || path == "/api/auth/status" {
        return true;
    }
    setup_mode && matches!(path,
        "/api/setup/send_code" | "/api/setup/verify_code" | "/api/setup/qr_login"
        | "/api/setup/qr_poll" | "/api/setup/state" | "/api/setup/complete"
        | "/api/setup/prefill" | "/api/bot/verify_token" | "/api/bot/save_token"
        | "/api/bot/auto_create")
}

fn unauthorized() -> Response {
    Response::json(401, &json!({
        "error": "Unauthorized. Provide valid token in Authorization header.",
        "code": error_code::UNAUTHORIZED,
    })).with_header("WWW-Authenticate", "Bearer".into())
}

// ---------------------------------------------------------------------------
// config.json access (same path rule as main.rs: $RCUB_CONFIG or config.json)
// ---------------------------------------------------------------------------

pub fn config_path() -> PathBuf {
    std::env::var("RCUB_CONFIG").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("config.json"))
}

/// chmod 0600 (original ensure_locked_after_write after every
/// config/session write). No-op off unix.
pub fn lock_file(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn lock_dir(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// config.py `_validate_config` texts, plus the api_id range grammers
/// needs (i32, positive — main.rs used to cast i64 `as i32` silently).
pub fn validate_config(config: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    for field in ["api_id", "api_hash", "phone"] {
        match config.get(field) {
            None | Some(Value::Null) => errors.push(format!("Missing required field: {field}")),
            Some(Value::String(v)) if v.is_empty() => {
                errors.push(format!("Missing required field: {field}"))
            }
            _ => {}
        }
    }
    if let Some(api_id) = config.get("api_id").filter(|v| !v.is_null()) {
        match api_id_value(api_id) {
            Some(n) if n > 0 => {}
            Some(_) => errors.push("api_id must be positive".into()),
            None => errors.push("api_id must be an integer".into()),
        }
    }
    if let Some(api_hash) = config.get("api_hash").filter(|v| !v.is_null()) {
        if !api_hash.is_string() { errors.push("api_hash must be a string".into()); }
    }
    if let Some(phone) = config.get("phone").filter(|v| !v.is_null()) {
        if !phone.is_string() { errors.push("phone must be a string".into()); }
    }
    if let Some(aliases) = config.get("aliases").filter(|v| !v.is_null()) {
        if !aliases.is_object() { errors.push("aliases must be a mapping".into()); }
    }
    errors
}

/// api_id as stored (number, or numeric string from env/wizard).
pub fn api_id_value(value: &Value) -> Option<i64> {
    let n = value.as_i64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))?;
    (n >= i32::MIN as i64 && n <= i32::MAX as i64).then_some(n)
}

fn config_api_id(config: &Value) -> Option<i64> {
    config.get("api_id").and_then(api_id_value).filter(|n| *n > 0)
}

/// ~/.MCUB/{sha256("{api_id}{api_hash}")[:16]}/.backup-config.json
/// (config.py `_get_backup_path`).
pub fn config_backup_path(config: &Value) -> Option<PathBuf> {
    let api_id = config.get("api_id")?;
    let api_id = match api_id {
        Value::Number(n) => n.to_string(),
        Value::String(v) if !v.is_empty() => v.clone(),
        _ => return None,
    };
    let api_hash = config.get("api_hash").and_then(|v| v.as_str()).filter(|v| !v.is_empty())?;
    let hash = &sha256_hex(format!("{api_id}{api_hash}").as_bytes())[..16];
    let home = std::env::var("HOME").ok().filter(|v| !v.is_empty())?;
    Some(PathBuf::from(home).join(".MCUB").join(hash).join(".backup-config.json"))
}

fn save_config_backup(config: &Value) {
    let Some(path) = config_backup_path(config) else { return };
    if let Some(dir) = path.parent() {
        if std::fs::create_dir_all(dir).is_err() { return; }
        lock_dir(dir);
        if let Some(mcub) = dir.parent() { lock_dir(mcub); }
    }
    if std::fs::write(&path, serde_json::to_string_pretty(config).unwrap_or_default()).is_ok() {
        lock_file(&path);
    }
}

/// config.py `_load_backup`: exact folder when creds are known, else
/// scan ~/.MCUB/*/.backup-config.json. Only valid backups count.
fn load_config_backup(config: &Value) -> Option<Value> {
    let load = |path: &Path| -> Option<Value> {
        let value: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        (value.is_object() && validate_config(&value).is_empty()).then_some(value)
    };
    if let Some(path) = config_backup_path(config) {
        return load(&path);
    }
    let home = std::env::var("HOME").ok().filter(|v| !v.is_empty())?;
    let entries = std::fs::read_dir(PathBuf::from(home).join(".MCUB")).ok()?;
    for entry in entries.flatten() {
        if let Some(value) = load(&entry.path().join(".backup-config.json")) {
            return Some(value);
        }
    }
    None
}

/// config.py `_env_config`: MCUB_API_ID / MCUB_API_HASH / MCUB_PHONE
/// override the file (and can complete it headless, without a file).
fn apply_env_creds(config: &mut Value) {
    let Some(obj) = config.as_object_mut() else { return };
    if let Ok(v) = std::env::var("MCUB_API_ID") {
        if !v.is_empty() {
            obj.insert("api_id".into(),
                v.trim().parse::<i64>().map(|n| json!(n)).unwrap_or_else(|_| json!(v)));
        }
    }
    for (env, key) in [("MCUB_API_HASH", "api_hash"), ("MCUB_PHONE", "phone")] {
        if let Ok(v) = std::env::var(env) {
            if !v.is_empty() { obj.insert(key.into(), json!(v)); }
        }
    }
}

/// Config exactly as stored on disk (no env overlay). A corrupted
/// file is restored from the ~/.MCUB backup, like the original's
/// restore prompt (non-interactive here: the panel has no stdin).
fn read_config_raw() -> Value {
    let path = config_path();
    let Ok(raw) = std::fs::read_to_string(&path) else { return json!({}) };
    match serde_json::from_str::<Value>(&raw) {
        Ok(value) if value.is_object() => value,
        _ => match load_config_backup(&json!({})) {
            Some(backup) => {
                eprintln!(" [web]: config.json is corrupted, restored from ~/.MCUB backup");
                let _ = write_config(&backup);
                backup
            }
            None => json!({}),
        },
    }
}

/// Effective config: file (or backup restore) + MCUB_* env creds.
fn read_config() -> Value {
    let mut config = read_config_raw();
    apply_env_creds(&mut config);
    config
}

fn write_config(config: &Value) -> io::Result<()> {
    let path = config_path();
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(config).unwrap_or_default())?;
    lock_file(&tmp);
    std::fs::rename(&tmp, &path)?;
    lock_file(&path);
    // Every successful write refreshes the backup (config.py save()).
    save_config_backup(config);
    Ok(())
}

/// Merge `patch` into config.json (top level). Values that are the
/// redaction placeholder are ignored so a masked GET can be POSTed back.
fn merge_config(patch: &Map<String, Value>) -> io::Result<Value> {
    let mut config = read_config_raw();
    let obj = config.as_object_mut().expect("read_config returns an object");
    for (key, value) in patch {
        if value.as_str() == Some("***") && is_secret_key(key) { continue; }
        obj.insert(key.clone(), value.clone());
    }
    write_config(&config)?;
    Ok(config)
}

fn redact_config(config: &Value) -> Value {
    fn walk(value: &mut Value) {
        match value {
            Value::Object(obj) => {
                for (key, v) in obj.iter_mut() {
                    if is_secret_key(key)
                        && v.as_str().map(|s| !s.is_empty()).unwrap_or(false)
                    {
                        *v = json!("***");
                    } else {
                        walk(v);
                    }
                }
            }
            Value::Array(arr) => arr.iter_mut().for_each(walk),
            _ => {}
        }
    }
    let mut out = config.clone();
    walk(&mut out);
    out
}

/// The placeholder example main.rs writes on a missing config must
/// not count as configured, or the wizard stays unreachable and the
/// kernel tries to log in with fake creds.
fn is_placeholder_config(config: &Value) -> bool {
    config_api_id(config) == Some(12345678)
        && config.get("phone").and_then(|v| v.as_str()) == Some("+10000000000")
}

fn config_is_configured(config: &Value) -> bool {
    !is_placeholder_config(config) && validate_config(config).is_empty()
}

/// Pure core of needs_setup(), for tests.
fn config_needs_setup(config: &Value, session_exists: bool) -> bool {
    !config_is_configured(config) || !session_exists
}

/// Original run_panel gate: wizard first when there is no usable
/// config (env creds included) or no session file. Main calls this
/// BEFORE creating its client / auth (see the header example).
pub fn needs_setup() -> bool {
    config_needs_setup(&read_config(), Path::new(&session_path()).exists())
}

/// --no-web / MCUB_NO_WEB=1 in the original; RCUB_NO_WEB accepted too.
pub fn web_disabled() -> bool {
    ["MCUB_NO_WEB", "RCUB_NO_WEB"].iter().any(|name| {
        std::env::var(name).map(|v| matches!(v.trim(), "1" | "true" | "yes" | "on"))
            .unwrap_or(false)
    })
}

/// $RCUB_WEB_ADDR, else $MCUB_HOST:$MCUB_PORT, else config
/// web_panel_host/web_panel_port, else 127.0.0.1:8080. (The original
/// run_panel defaults the host to 0.0.0.0; RCUB keeps localhost —
/// set MCUB_HOST=0.0.0.0 explicitly to expose the panel.)
pub fn default_web_addr() -> String {
    if let Ok(addr) = std::env::var("RCUB_WEB_ADDR") {
        if !addr.trim().is_empty() { return addr; }
    }
    let config = read_config();
    let host = std::env::var("MCUB_HOST").ok().filter(|v| !v.trim().is_empty())
        .or_else(|| config.get("web_panel_host").and_then(|v| v.as_str())
            .filter(|v| !v.is_empty()).map(|v| v.to_string()))
        .unwrap_or_else(|| "127.0.0.1".into());
    let port = std::env::var("MCUB_PORT").ok().and_then(|v| v.trim().parse::<u16>().ok())
        .or_else(|| config.get("web_panel_port").and_then(|v| v.as_u64())
            .and_then(|v| u16::try_from(v).ok()))
        .unwrap_or(8080);
    format!("{host}:{port}")
}

/// Original reconnect backoff: reconnect_delay(5) * min(attempt, 10).
pub fn reconnect_delay(attempt: u32) -> Duration {
    Duration::from_secs(5 * u64::from(attempt.max(1).min(10)))
}

/// api_extender prefix: $MCUB_WEB_API_PREFIX, else
/// config `web_api_extender.prefix`, else /api/ext (original setup()).
fn ext_prefix(config: &Value) -> String {
    let raw = std::env::var("MCUB_WEB_API_PREFIX").ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| config.get("web_api_extender")
            .and_then(|v| v.get("prefix")).and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| DEFAULT_EXT_PREFIX.to_string());
    normalize_prefix(&raw)
}

pub fn normalize_prefix(prefix: &str) -> String {
    let mut value = prefix.trim().to_string();
    if value.is_empty() { value = DEFAULT_EXT_PREFIX.into(); }
    if !value.starts_with('/') { value = format!("/{value}"); }
    let value = value.trim_end_matches('/').to_string();
    if value.is_empty() { "/".into() } else { value }
}

// ---------------------------------------------------------------------------
// Panel state, in-memory logs
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
pub struct LogEntry {
    pub time: u64,
    pub level: String,
    pub message: String,
    pub source: String,
}

#[derive(Default)]
struct SetupState {
    awaiting_code: bool,
    awaiting_2fa: bool,
    awaiting_qr: bool,
    done: bool,
    phone: Option<String>,
    api_id: i64,
    api_hash: String,
    client: Option<grammers_client::Client>,
    session: Option<Arc<grammers_session::storages::SqliteSession>>,
    login_token: Option<grammers_client::client::LoginToken>,
    password_token: Option<grammers_client::client::PasswordToken>,
    qr_url: Option<String>,
}

struct WebState {
    started: Instant,
    auth: RwLock<Auth>,
    setup: Mutex<SetupState>,
    logs: Mutex<VecDeque<LogEntry>>,
    addr: String,
    token: Option<String>,
    bot_running: Mutex<bool>,
    /// start_setup_wizard(): setup routes stay public until complete,
    /// even when config+session already exist (forced re-auth).
    force_setup: std::sync::atomic::AtomicBool,
    /// Set by /api/setup/complete; wait_setup_complete() sleeps on it.
    setup_complete: std::sync::atomic::AtomicBool,
    setup_notify: tokio::sync::Notify,
}

impl WebState {
    fn new(addr: String, token: Option<String>, auth: Auth, force_setup: bool) -> Self {
        WebState {
            started: Instant::now(),
            auth: RwLock::new(auth),
            setup: Mutex::new(SetupState::default()),
            logs: Mutex::new(VecDeque::new()),
            addr,
            token,
            bot_running: Mutex::new(false),
            force_setup: std::sync::atomic::AtomicBool::new(force_setup),
            setup_complete: std::sync::atomic::AtomicBool::new(false),
            setup_notify: tokio::sync::Notify::new(),
        }
    }
    fn in_setup_mode(&self, config: &Value) -> bool {
        use std::sync::atomic::Ordering;
        self.force_setup.load(Ordering::SeqCst)
            || config_needs_setup(config, Path::new(&session_path()).exists())
    }
    fn signal_setup_complete(&self) {
        use std::sync::atomic::Ordering;
        self.force_setup.store(false, Ordering::SeqCst);
        self.setup_complete.store(true, Ordering::SeqCst);
        self.setup_notify.notify_waiters();
    }
}

impl WebState {
    fn log(&self, level: &str, message: impl Into<String>) {
        push_log_entry(&self.logs, LogEntry {
            time: now_unix(), level: level.into(), message: message.into(), source: "web".into(),
        });
    }
}

fn push_log_entry(logs: &Mutex<VecDeque<LogEntry>>, entry: LogEntry) {
    if let Ok(mut guard) = logs.lock() {
        guard.push_back(entry);
        while guard.len() > MAX_LOG_ENTRIES { guard.pop_front(); }
    }
}

fn global_logs() -> &'static Mutex<VecDeque<LogEntry>> {
    static LOGS: OnceLock<Mutex<VecDeque<LogEntry>>> = OnceLock::new();
    LOGS.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// Feed a line into the /api/logs ring buffer from the kernel side.
pub fn push_log(level: &str, message: impl Into<String>) {
    push_log_entry(global_logs(), LogEntry {
        time: now_unix(), level: level.into(), message: message.into(), source: "kernel".into(),
    });
}

// ---------------------------------------------------------------------------
// api_extender extensible endpoint registry
// ---------------------------------------------------------------------------

pub type ExtHandler = Arc<dyn Fn(&Request) -> Response + Send + Sync>;

#[derive(Clone)]
struct ExtEndpoint {
    method: String,
    pattern: String,
    handler: ExtHandler,
}

/// Registry of custom api_extender endpoints. Patterns are `/`-separated;
/// a `{name}` segment captures one path segment into `Request::params`.
/// Custom endpoints are matched before the built-ins, so they can also
/// override a built-in route.
#[derive(Default)]
pub struct EndpointRegistry {
    endpoints: Vec<ExtEndpoint>,
}

impl EndpointRegistry {
    pub fn new() -> Self { Self::default() }

    pub fn register<F>(&mut self, method: &str, pattern: &str, handler: F)
    where F: Fn(&Request) -> Response + Send + Sync + 'static {
        self.endpoints.push(ExtEndpoint {
            method: method.to_ascii_uppercase(),
            pattern: normalize_prefix(pattern),
            handler: Arc::new(handler),
        });
    }

    pub fn routes(&self) -> Vec<Value> {
        self.endpoints.iter()
            .map(|e| json!({"method": e.method, "path": e.pattern, "custom": true}))
            .collect()
    }

    /// `path` is the full request path; patterns are matched against it
    /// and against the same path with a trailing `/v1` segment removed
    /// from the prefix (the original's compatibility alias).
    pub fn dispatch(&self, req: &Request) -> Option<Response> {
        for endpoint in &self.endpoints {
            if endpoint.method != req.method { continue; }
            if let Some(params) = match_pattern(&endpoint.pattern, &req.path) {
                let mut req = req.clone();
                req.params = params;
                return Some((endpoint.handler)(&req));
            }
        }
        None
    }
}

pub fn match_pattern(pattern: &str, path: &str) -> Option<HashMap<String, String>> {
    let p: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let a: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if p.len() != a.len() { return None; }
    let mut params = HashMap::new();
    for (want, got) in p.iter().zip(a.iter()) {
        if want.starts_with('{') && want.ends_with('}') {
            params.insert(want[1..want.len() - 1].to_string(), got.to_string());
        } else if want != got {
            return None;
        }
    }
    Some(params)
}

fn global_registry() -> &'static RwLock<EndpointRegistry> {
    static REGISTRY: OnceLock<RwLock<EndpointRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(EndpointRegistry::new()))
}

/// Register a custom api_extender endpoint on the running panel, e.g.
/// `register_ext_endpoint("GET", "/api/ext/ping", |_| Response::success(json!("pong"), None))`.
pub fn register_ext_endpoint<F>(method: &str, pattern: &str, handler: F)
where F: Fn(&Request) -> Response + Send + Sync + 'static {
    if let Ok(mut registry) = global_registry().write() {
        registry.register(method, pattern, handler);
    }
}

pub fn ext_custom_routes() -> Vec<Value> {
    global_registry().read().map(|r| r.routes()).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Small shared helpers for handlers
// ---------------------------------------------------------------------------

fn pagination(req: &Request) -> (usize, usize) {
    let page = req.query_get("page").and_then(|v| v.parse().ok()).unwrap_or(1usize).max(1);
    let page_size = req.query_get("pageSize").and_then(|v| v.parse().ok())
        .unwrap_or(20usize).clamp(1, 100);
    (page, page_size)
}

fn paginate(items: Vec<Value>, page: usize, page_size: usize) -> (Vec<Value>, Value) {
    let total = items.len();
    let total_pages = ((total + page_size - 1) / page_size).max(1);
    let page = page.min(total_pages);
    let start = (page - 1) * page_size;
    let slice = items.into_iter().skip(start).take(page_size).collect();
    (slice, json!({"total": total, "page": page, "pageSize": page_size, "totalPages": total_pages}))
}

fn body_json(req: &Request) -> Result<Value, Response> {
    req.json().map_err(|_| Response::api_error(400, error_code::INVALID_JSON, "Invalid JSON body"))
}

fn body_json_legacy(req: &Request) -> Result<Value, Response> {
    req.json().map_err(|_| Response::legacy_error(400, "Invalid JSON"))
}

fn str_field<'a>(data: &'a Value, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|n| data.get(n).and_then(|v| v.as_str())).filter(|s| !s.trim().is_empty())
}

fn missing_field(field: &str) -> Response {
    Response::api_error(400, error_code::MISSING_FIELD,
                        &format!("Missing required field '{field}'"))
}

fn client_unavailable(what: &str, request_echo: Value) -> Response {
    Response::api_error_details(503, error_code::CLIENT_UNAVAILABLE,
        &format!("Telegram client is not available ({what}: no authorized session)"),
        request_echo)
}

fn list_modules() -> Vec<Value> {
    let dir = std::env::var("RCUB_MODULES_DIR").unwrap_or_else(|_| "modules_loaded".into());
    let mut modules = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".py") || name.ends_with(".rs") {
                let meta = entry.metadata().ok();
                modules.push(json!({
                    "name": name.trim_end_matches(".py").trim_end_matches(".rs"),
                    "file": name,
                    "size": meta.as_ref().map(|m| m.len()).unwrap_or(0),
                    "modified": meta.and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs()).unwrap_or(0),
                }));
            }
        }
    }
    modules.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    modules
}

fn list_commands(config: &Value) -> Vec<Value> {
    let path = std::env::var("RCUB_COMMANDS").unwrap_or_else(|_| "commands.json".into());
    let raw: Vec<Value> = std::fs::read_to_string(&path).ok()
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let aliases = config.get("aliases").and_then(|v| v.as_object());
    raw.iter().filter_map(|c| {
        let name = c.get("name")?.as_str()?;
        let mut docs = Map::new();
        for (locale, key) in [("en", "doc_en"), ("ru", "doc_ru")] {
            if let Some(doc) = c.get(key).and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                docs.insert(locale.into(), json!(doc));
            }
        }
        let cmd_aliases: Vec<Value> = aliases.map(|a| a.iter()
            .filter(|(_, target)| target.as_str()
                .map(|t| t.split_whitespace().next() == Some(name)).unwrap_or(false))
            .map(|(alias, _)| json!(alias)).collect()).unwrap_or_default();
        Some(json!({
            "name": name,
            "module": c.get("module").cloned().unwrap_or(Value::Null),
            "channel": c.get("channel").cloned().unwrap_or(json!("command")),
            "description": c.get("doc_en").cloned().unwrap_or(json!("")),
            "docs": docs,
            "aliases": cmd_aliases,
        }))
    }).collect()
}

// ---------------------------------------------------------------------------
// Core panel routes (routes.py + /api/status|config|modules|logs|plugins)
// ---------------------------------------------------------------------------

fn setup_status(state: &WebState, config: &Value) -> Value {
    let setup = state.setup.lock()
        .map(|s| (s.awaiting_code, s.awaiting_2fa, s.done, s.awaiting_qr))
        .unwrap_or((false, false, false, false));
    let configured = config_is_configured(config);
    let has_session = Path::new(&session_path()).exists()
        || Path::new("user_session.session").exists();
    json!({
        "has_session": has_session,
        "awaiting_code": setup.0,
        "awaiting_2fa": setup.1,
        "awaiting_qr": setup.3,
        "done": setup.2,
        "needs_reauth": configured && !has_session,
        "configured": configured,
    })
}

fn handle_status(state: &WebState) -> Response {
    let config = read_config();
    let uptime = state.started.elapsed().as_secs();
    Response::json(200, &json!({
        "ok": true,
        "service": "rcub-web",
        "version": VERSION,
        "author": "@buthot",
        "time": now_unix(),
        "uptime": fmt_uptime(uptime),
        "uptime_secs": uptime,
        "auth_enabled": state.auth.read().map(|a| a.enabled()).unwrap_or(false),
        "config_exists": config_path().exists(),
        "configured": config_is_configured(&config),
        "setup": setup_status(state, &config),
        "modules_count": list_modules().len(),
        "plugins": ["api_extender", "telegram_api"],
        "api_prefix": ext_prefix(&config),
    }))
}

fn handle_config(req: &Request, state: &WebState) -> Response {
    match req.method.as_str() {
        "GET" => {
            let config = read_config();
            let reveal = matches!(req.query_get("reveal"), Some("1") | Some("true"))
                && state.auth.read().map(|a| a.enabled()).unwrap_or(false);
            Response::json(200, &json!({
                "success": true,
                "config": if reveal { config } else { redact_config(&config) },
                "redacted": !reveal,
            }))
        }
        "POST" | "PUT" => {
            let data = match body_json(req) { Ok(v) => v, Err(r) => return r };
            let Some(patch) = data.as_object() else {
                return Response::api_error(400, error_code::INVALID_FIELD,
                                           "Config body must be a JSON object");
            };
            let replace = matches!(req.query_get("replace"), Some("1") | Some("true"));
            let result = if replace {
                let mut clean = patch.clone();
                clean.retain(|k, v| !(v.as_str() == Some("***") && is_secret_key(k)));
                write_config(&Value::Object(clean.clone())).map(|_| Value::Object(clean))
            } else {
                merge_config(patch)
            };
            match result {
                Ok(config) => {
                    state.log("INFO", "config.json updated via web panel");
                    Response::json(200, &json!({
                        "success": true, "message": "Config saved",
                        "config": redact_config(&config),
                    }))
                }
                Err(e) => Response::api_error(500, error_code::CONFIG_UNAVAILABLE,
                                              &format!("Failed to write config.json: {e}")),
            }
        }
        _ => method_not_allowed("GET, POST"),
    }
}

fn handle_modules(req: &Request) -> Response {
    if req.method != "GET" { return method_not_allowed("GET"); }
    let (page, page_size) = pagination(req);
    let (items, meta) = paginate(list_modules(), page, page_size);
    Response::json(200, &json!({"success": true, "modules": items, "data": items, "meta": meta}))
}

fn tail_log_files(limit: usize) -> Vec<LogEntry> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("RCUB_LOG") { paths.push(PathBuf::from(p)); }
    for name in ["rcub.log", "mcub.log", "userbot.log"] {
        let p = PathBuf::from(name);
        if p.exists() { paths.push(p); }
    }
    if let Ok(entries) = std::fs::read_dir("logs") {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().ends_with(".log") {
                paths.push(entry.path());
            }
        }
    }
    let mut out = Vec::new();
    for path in paths {
        if let Ok(content) = std::fs::read_to_string(&path) {
            let source = path.to_string_lossy().to_string();
            for line in content.lines().rev().take(limit).collect::<Vec<_>>().into_iter().rev() {
                if line.trim().is_empty() { continue; }
                let upper = line.to_ascii_uppercase();
                let level = ["ERROR", "WARNING", "WARN", "INFO", "DEBUG"]
                    .iter().find(|l| upper.contains(**l))
                    .map(|l| if *l == "WARN" { "WARNING" } else { l })
                    .unwrap_or("INFO");
                out.push(LogEntry { time: 0, level: level.into(),
                                    message: line.to_string(), source: source.clone() });
            }
        }
    }
    out
}

fn handle_logs(req: &Request, state: &WebState) -> Response {
    if req.method != "GET" { return method_not_allowed("GET"); }
    let limit = req.query_get("limit").and_then(|v| v.parse().ok())
        .unwrap_or(200usize).clamp(1, 2000);
    let level_filter = req.query_get("level").map(|s| s.to_ascii_uppercase());
    let query = req.query_get("q").map(|s| s.to_ascii_lowercase());
    let mut entries: Vec<LogEntry> = tail_log_files(limit);
    if let Ok(guard) = global_logs().lock() { entries.extend(guard.iter().cloned()); }
    if let Ok(guard) = state.logs.lock() { entries.extend(guard.iter().cloned()); }
    entries.retain(|e| level_filter.as_ref().map(|l| &e.level == l).unwrap_or(true)
        && query.as_ref().map(|q| e.message.to_ascii_lowercase().contains(q)).unwrap_or(true));
    let total = entries.len();
    let entries: Vec<Value> = entries.into_iter().rev().take(limit)
        .collect::<Vec<_>>().into_iter().rev()
        .map(|e| serde_json::to_value(e).unwrap_or(Value::Null)).collect();
    Response::json(200, &json!({
        "success": true, "logs": entries, "data": entries,
        "meta": {"total": total, "limit": limit},
    }))
}

fn plugin_catalog(config: &Value) -> Vec<Value> {
    let prefix = ext_prefix(config);
    let ext_routes: Vec<Value> = EXT_ROUTES.iter()
        .map(|(m, p)| json!({"method": m, "path": format!("{prefix}{p}")})).collect();
    let tg_routes: Vec<Value> = TELEGRAM_ROUTES.iter()
        .map(|(m, p)| json!({"method": m, "path": format!("{prefix}{p}")})).collect();
    vec![
        json!({"name": "api_extender", "loaded": true, "prefix": prefix,
               "routes": ext_routes, "custom_routes": ext_custom_routes()}),
        json!({"name": "telegram_api", "loaded": true, "prefix": prefix,
               "routes": tg_routes}),
    ]
}

fn handle_plugins(req: &Request) -> Response {
    if req.method != "GET" { return method_not_allowed("GET"); }
    let plugins = plugin_catalog(&read_config());
    Response::json(200, &json!({"success": true, "plugins": plugins, "data": plugins}))
}

fn method_not_allowed(allow: &str) -> Response {
    Response::api_error(405, error_code::METHOD_NOT_ALLOWED, "Method not allowed")
        .with_header("Allow", allow.into())
}

// --- Telegram client (grammers) owned by the panel -------------------------

fn session_path() -> String {
    std::env::var("RCUB_SESSION").unwrap_or_else(|_| "rcub.session".into())
}

const SETUP_SESSION: &str = "_mcub_setup_tmp.session";

// --- Proxy (client.py:163-194 validation, grammers socks5) -----------------
//
// Original accepts dict {proxy_type, addr, port, username?, password?,
// rdns?} or tuple/list [type, addr, port, rdns?, username?, password?]
// with proxy_type socks5/socks4/http or PySocks codes 1/2/3, and
// ignores an invalid proxy with an exact log line. grammers only
// speaks socks5://[user:pass@]host:port, so socks4/http are ignored
// too — but loudly, never silently direct.

fn py_repr(value: &Value) -> String {
    match value {
        Value::String(v) => format!("'{v}'"),
        Value::Null => "None".into(),
        Value::Bool(v) => if *v { "True".into() } else { "False".into() },
        other => other.to_string(),
    }
}

fn py_type_name(value: &Value) -> &'static str {
    match value {
        Value::String(_) => "str",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::Bool(_) => "bool",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
        Value::Null => "NoneType",
    }
}

fn percent_encode(s: &str) -> String {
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

/// Validate `config["proxy"]` and translate it to a grammers
/// socks5 URL. Ok(None) = no proxy configured; Err(msg) = proxy
/// present but unusable, msg is the original's log line (caller logs
/// it and continues direct, like the original).
pub fn proxy_url_from_config(config: &Value) -> Result<Option<String>, String> {
    let Some(proxy) = config.get("proxy") else { return Ok(None) };
    if proxy.is_null() || proxy.as_bool() == Some(false)
        || proxy.as_str().map(|v| v.is_empty()).unwrap_or(false)
    {
        return Ok(None);
    }
    let (proxy_type, addr, port, username, password) = match proxy {
        Value::Object(map) => {
            let missing: Vec<&str> = ["proxy_type", "addr", "port"].into_iter()
                .filter(|k| !map.contains_key(*k)).collect();
            if !missing.is_empty() {
                let missing = missing.iter().map(|k| format!("'{k}'"))
                    .collect::<Vec<_>>().join(", ");
                return Err(format!(
                    "Proxy config missing required keys: {{{missing}}}. Expected: proxy_type, addr, port. Proxy will be ignored."));
            }
            (map["proxy_type"].clone(), map["addr"].clone(), map["port"].clone(),
             map.get("username").cloned(), map.get("password").cloned())
        }
        Value::Array(items) if items.len() >= 3 => {
            // Telethon tuple: (type, addr, port, rdns, username, password)
            (items[0].clone(), items[1].clone(), items[2].clone(),
             items.get(4).cloned(), items.get(5).cloned())
        }
        Value::Array(_) => {
            return Err("Proxy config missing required keys: {'port'}. Expected: proxy_type, addr, port. Proxy will be ignored.".into());
        }
        other => {
            return Err(format!(
                "Proxy config must be a dict or tuple, got {}. Proxy will be ignored.",
                py_type_name(other)));
        }
    };
    let kind = match &proxy_type {
        Value::String(v) => match v.to_ascii_lowercase().as_str() {
            "socks5" => "socks5",
            "socks4" => "socks4",
            "http" => "http",
            _ => return Err(format!(
                "Unknown proxy_type={}. Expected one of: socks5, socks4, http. Proxy will be ignored.", py_repr(&proxy_type))),
        },
        Value::Number(n) => match n.as_i64() {
            Some(1) => "socks5",
            Some(2) => "socks4",
            Some(3) => "http",
            _ => return Err(format!(
                "Unknown proxy_type={}. Expected one of: socks5, socks4, http. Proxy will be ignored.", py_repr(&proxy_type))),
        },
        _ => return Err(format!(
            "Unknown proxy_type={}. Expected one of: socks5, socks4, http. Proxy will be ignored.", py_repr(&proxy_type))),
    };
    if kind != "socks5" {
        return Err(format!(
            "Proxy type {kind} is not supported by grammers (only socks5). Proxy will be ignored."));
    }
    let Some(addr) = addr.as_str().filter(|v| !v.trim().is_empty()) else {
        return Err("Proxy config missing required keys: {'addr'}. Expected: proxy_type, addr, port. Proxy will be ignored.".into());
    };
    let port = port.as_u64()
        .or_else(|| port.as_str().and_then(|v| v.trim().parse().ok()))
        .filter(|v| (1..=65535).contains(v));
    let Some(port) = port else {
        return Err(format!(
            "Invalid proxy port={}. Proxy will be ignored.", py_repr(&port_value(&proxy))));
    };
    let host = if addr.contains(':') && !addr.starts_with('[') {
        format!("[{addr}]") // bare IPv6
    } else {
        addr.to_string()
    };
    let user = username.as_ref().and_then(|v| v.as_str()).filter(|v| !v.is_empty());
    let pass = password.as_ref().and_then(|v| v.as_str()).filter(|v| !v.is_empty());
    let auth = match (user, pass) {
        (Some(u), Some(pw)) => format!("{}:{}@", percent_encode(u), percent_encode(pw)),
        (Some(u), None) => format!("{}@", percent_encode(u)),
        _ => String::new(),
    };
    Ok(Some(format!("socks5://{auth}{host}:{port}")))
}

fn port_value(proxy: &Value) -> Value {
    match proxy {
        Value::Object(map) => map.get("port").cloned().unwrap_or(Value::Null),
        Value::Array(items) => items.get(2).cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// ConnectionParams shared by every pool the panel creates, and
/// exported for main's own SenderPool::with_configuration: proxy from
/// config (invalid proxy logged with the original line, then direct),
/// flood_sleep_threshold=30 + request_retries=3 (AutoSleep tries=3,
/// threshold=30s, io errors as 1s flood), app_version "{VERSION}
/// 64-bit", lang en / system en-US (client.py:214-232). Device model
/// / system version stay grammers defaults here.
pub fn connection_params(config: &Value) -> grammers_mtsender::ConnectionParams {
    let proxy_url = match proxy_url_from_config(config) {
        Ok(url) => url,
        Err(msg) => {
            eprintln!(" [web]: {msg}");
            push_log("ERROR", msg);
            None
        }
    };
    grammers_mtsender::ConnectionParams {
        app_version: format!("{VERSION} 64-bit"),
        lang_code: "en".into(),
        system_lang_code: "en-US".into(),
        proxy_url,
        retry_policy: Box::new(grammers_mtsender::AutoSleep {
            tries: std::num::NonZeroU32::new(3).expect("3 is non-zero"),
            threshold: Duration::from_secs(30),
            io_errors_as_flood_of: Some(Duration::from_secs(1)),
        }),
        ..Default::default()
    }
}

// --- FloodWait / friendly setup errors (routes.py) --------------------------

/// Seconds out of a grammers flood error text:
/// "rpc error 420: FLOOD_WAIT caused by auth.SendCode (value: 31)",
/// Telethon-shaped "FLOOD_WAIT_31", "SLOWMODE_WAIT_12", etc.
pub fn flood_wait_seconds(message: &str) -> Option<u64> {
    let upper = message.to_ascii_uppercase();
    if !upper.contains("FLOOD") && !upper.contains("SLOWMODE") && !upper.contains("SLOW_MODE") {
        return None;
    }
    for marker in ["FLOOD_WAIT_", "SLOWMODE_WAIT_", "SLOW_MODE_WAIT_"] {
        if let Some(rest) = upper.split(marker).nth(1) {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = digits.parse() { return Some(n); }
        }
    }
    if let Some(rest) = upper.split("(VALUE:").nth(1) {
        let digits: String = rest.trim_start().chars()
            .take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse() { return Some(n); }
    }
    None
}

/// routes.py `_friendly_error`, verbatim.
pub fn friendly_error(message: &str) -> String {
    let low = message.to_ascii_lowercase();
    if low.contains("api_id") || low.contains("api_hash") {
        return "Invalid API ID or API Hash".into();
    }
    if low.contains("phone") && low.contains("invalid") {
        return "Invalid phone number".into();
    }
    if low.contains("connection") || low.contains("connect") {
        return format!("Connection failed - check your internet. {message}");
    }
    if message.is_empty() { "Unknown error".into() } else { message.to_string() }
}

/// send_code flood: HTTP 400, "Too many attempts. Wait {s} seconds."
fn send_code_error(message: &str) -> Response {
    match flood_wait_seconds(message) {
        Some(seconds) => Response::legacy_error(400,
            &format!("Too many attempts. Wait {seconds} seconds.")),
        None => Response::legacy_error(400, &friendly_error(message)),
    }
}

/// verify_code flood: HTTP 429, "Too many attempts - wait {s}s".
/// Expired/invalid code and bad 2FA password get the original texts.
fn verify_code_error(message: &str) -> Response {
    let upper = message.to_ascii_uppercase();
    if let Some(seconds) = flood_wait_seconds(message) {
        return Response::legacy_error(429,
            &format!("Too many attempts - wait {seconds}s"));
    }
    if upper.contains("PHONE_CODE_EXPIRED") {
        return Response::legacy_error(400, "Code expired - go back and request a new one");
    }
    if upper.contains("PHONE_CODE_INVALID") {
        return Response::legacy_error(400, "Invalid code - please check and try again");
    }
    if upper.contains("PASSWORD_HASH_INVALID") {
        return Response::legacy_error(400, "Incorrect 2FA password");
    }
    Response::legacy_error(400, &friendly_error(message))
}

async fn make_client_with_session(api_id: i64, session_file: &str)
    -> Result<(grammers_client::Client,
               Arc<grammers_session::storages::SqliteSession>), String>
{
    let session = Arc::new(
        grammers_session::storages::SqliteSession::open(session_file)
            .await
            .map_err(|e| e.to_string())?,
    );
    lock_file(Path::new(session_file));
    // Proxy/retry/app/lang from config for every panel pool. The
    // original gives proxy only to the main client; setup/telegram_api
    // getting it too is a conscious deviation — behind a proxy the
    // wizard could not log in at all otherwise.
    let pool = grammers_mtsender::SenderPool::with_configuration(
        Arc::clone(&session), api_id as i32, connection_params(&read_config()));
    let client = grammers_client::Client::new(pool.handle.clone());
    let runner = pool.runner;
    let updates = pool.updates;
    tokio::spawn(async move {
        let _updates = updates;
        let _ = runner.run().await;
    });
    Ok((client, session))
}

async fn make_client(api_id: i64, session_file: &str)
    -> Result<grammers_client::Client, String>
{
    Ok(make_client_with_session(api_id, session_file).await?.0)
}

/// Cached telegram_api client: (client, known_authorized). Main can
/// inject its own client with set_telegram_client() so the panel does
/// not open a second SenderPool on the same session file
/// (AUTH_KEY_DUPLICATED / sqlite lock risk).
fn tg_cell() -> &'static tokio::sync::Mutex<Option<(grammers_client::Client, bool)>> {
    static TG: OnceLock<tokio::sync::Mutex<Option<(grammers_client::Client, bool)>>> =
        OnceLock::new();
    TG.get_or_init(|| tokio::sync::Mutex::new(None))
}

/// Hand the panel the kernel's already-authorized client. Call after
/// main auth; telegram_api then shares the main SenderPool.
pub fn set_telegram_client(client: grammers_client::Client) {
    if let Ok(mut guard) = tg_cell().try_lock() {
        *guard = Some((client, true));
    } else {
        tokio::spawn(async move {
            *tg_cell().lock().await = Some((client, true));
        });
    }
}

/// Drop the cached telegram_api client (setup complete/reset, account
/// switch). A panel-owned pool is disconnected; an injected main
/// client sharing the pool is disconnected too, so main should only
/// clear a client it no longer uses, or re-inject after.
pub fn clear_telegram_client() {
    if let Ok(mut guard) = tg_cell().try_lock() {
        if let Some((client, _)) = guard.take() { client.disconnect(); }
    }
}

/// Cached authorized client over rcub.session for telegram_api.
/// One pool is created and reused (its senders reconnect internally);
/// the authorization probe retries network errors with the original
/// backoff instead of spawning a fresh pool per request.
async fn tg_client() -> Result<grammers_client::Client, Response> {
    let mut guard = tg_cell().lock().await;
    if let Some((client, true)) = guard.as_ref() {
        return Ok(client.clone());
    }
    let client = match guard.as_ref() {
        Some((client, _)) => client.clone(),
        None => {
            let config = read_config();
            let Some(api_id) = config_api_id(&config) else {
                return Err(client_unavailable("telegram_api",
                    json!({"reason": "api_id not configured"})));
            };
            if !Path::new(&session_path()).exists() {
                return Err(client_unavailable("telegram_api",
                    json!({"reason": "no session, run setup"})));
            }
            let client = make_client(api_id, &session_path()).await
                .map_err(|e| client_unavailable("telegram_api", json!({"reason": e})))?;
            *guard = Some((client.clone(), false));
            client
        }
    };
    // Reconnect probe: Ok(false) is a real "not authorized" (no
    // retry); Err/timeout is network — back off 5s, 10s like
    // _run_with_reconnect, then give up for this request only.
    for attempt in 1..=3u32 {
        match tokio::time::timeout(Duration::from_secs(20), client.is_authorized()).await {
            Ok(Ok(true)) => {
                if attempt > 1 {
                    push_log("INFO", "Client reconnected successfully");
                }
                if let Some(slot) = guard.as_mut() { slot.1 = true; }
                return Ok(client);
            }
            Ok(Ok(false)) => break,
            _ => {
                if attempt == 3 { break; }
                push_log("WARNING",
                    format!("Connection lost, attempt {attempt}, retrying..."));
                tokio::time::sleep(reconnect_delay(attempt)).await;
            }
        }
    }
    Err(client_unavailable("telegram_api",
        json!({"reason": "session is not authorized, run setup"})))
}

fn tg_error(code: &str, e: impl std::fmt::Display) -> Response {
    Response::api_error(500, code, &e.to_string())
}

fn b64url_nopad(data: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let v = ((chunk[0] as u32) << 16)
            | ((*chunk.get(1).unwrap_or(&0) as u32) << 8)
            | (*chunk.get(2).unwrap_or(&0) as u32);
        out.push(ALPHABET[(v >> 18) as usize & 63] as char);
        out.push(ALPHABET[(v >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(v >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[v as usize & 63] as char);
        }
    }
    out
}

async fn setup_new_client(state: &WebState, api_id: i64, api_hash: &str,
                          phone: Option<String>)
    -> Result<grammers_client::Client, Response>
{
    // routes.py: cleanup the previous attempt's client, fresh temp
    // session for every setup attempt. Creds live only in state here;
    // config.json is written in finish_setup, after auth succeeds —
    // writing them first made config_is_configured true and closed
    // the public setup routes after one failed attempt.
    if let Ok(mut setup) = state.setup.lock() {
        if let Some(old) = setup.client.take() { old.disconnect(); }
    }
    for name in [SETUP_SESSION, "_mcub_setup_tmp.session-journal",
                 "_mcub_setup_tmp.session-wal", "_mcub_setup_tmp.session-shm"] {
        let _ = std::fs::remove_file(name);
    }
    let (client, session) = make_client_with_session(api_id, SETUP_SESSION).await
        .map_err(|e| Response::legacy_error(400, &format!("Cannot create Telegram client: {e}")))?;
    if let Ok(mut setup) = state.setup.lock() {
        *setup = SetupState {
            api_id,
            api_hash: api_hash.to_string(),
            phone,
            client: Some(client.clone()),
            session: Some(session),
            ..Default::default()
        };
    }
    Ok(client)
}

/// Login succeeded: persist config, mark done. The temp session is moved
/// onto rcub.session in handle_setup_complete (bot step comes first in
/// the wizard, like the original start_kernel=False flow).
fn finish_setup(state: &WebState, phone: Option<String>) -> Response {
    let (api_id, api_hash, phone, awaiting_2fa) = {
        let mut setup = match state.setup.lock() {
            Ok(s) => s,
            Err(_) => return Response::legacy_error(500, "setup state poisoned"),
        };
        if let Some(phone) = phone.filter(|v| !v.is_empty()) {
            setup.phone = Some(phone);
        }
        setup.done = true;
        setup.awaiting_code = false;
        setup.awaiting_qr = false;
        // Original QR fallback chain ends in "+unknown"; an empty
        // phone here used to make /complete refuse a finished login.
        let phone = setup.phone.clone().filter(|v| !v.is_empty())
            .unwrap_or_else(|| "+unknown".into());
        (setup.api_id, setup.api_hash.clone(), phone, setup.awaiting_2fa)
    };
    // _finish_setup writes the full default config (language "ru");
    // existing extra keys (proxy, web_panel_token, inline bot, ...)
    // are preserved, defaults only fill what is absent.
    let mut config = read_config_raw();
    let obj = config.as_object_mut().expect("read_config_raw returns an object");
    obj.insert("api_id".into(), json!(api_id));
    obj.insert("api_hash".into(), json!(api_hash));
    obj.insert("phone".into(), json!(phone));
    obj.insert("2fa_enabled".into(), json!(awaiting_2fa));
    for (key, value) in [
        ("command_prefix", json!(".")),
        ("aliases", json!({})),
        ("healthcheck_interval", json!(30)),
        ("developer_chat_id", Value::Null),
        ("language", json!("ru")),
        ("proxy", Value::Null),
        ("inline_bot_token", Value::Null),
        ("inline_bot_username", Value::Null),
        ("test_phone", Value::Null),
        ("test_bot_token", Value::Null),
        ("db_version", json!(2)),
    ] {
        obj.entry(key.to_string()).or_insert(value);
    }
    if let Err(e) = write_config(&config) {
        return Response::legacy_error(500, &format!("Failed to save config: {e}"));
    }
    if let Ok(mut setup) = state.setup.lock() {
        setup.awaiting_2fa = false;
    }
    state.log("INFO", "[setup] auth ok, config.json written");
    Response::json(200, &json!({
        "success": true,
        "message": "Setup complete! Kernel is starting…",
        "start_kernel": false,
    }))
}

async fn handle_setup_send_code(req: &Request, state: &WebState) -> Response {
    let data = match body_json_legacy(req) { Ok(v) => v, Err(r) => return r };
    let api_id = data.get("api_id").cloned().unwrap_or(Value::Null);
    let api_id_num = api_id_value(&api_id).unwrap_or(0);
    if api_id_num <= 0 { return Response::legacy_error(400, "API ID must be a number"); }
    let Some(api_hash) = str_field(&data, &["api_hash"]).map(|s| s.trim().to_string()) else {
        return Response::legacy_error(400, "API Hash is required");
    };
    let Some(phone) = str_field(&data, &["phone"]).map(|s| s.trim().to_string()) else {
        return Response::legacy_error(400, "Phone must start with + (e.g. +1234567890)");
    };
    if !phone.starts_with('+') {
        return Response::legacy_error(400, "Phone must start with + (e.g. +1234567890)");
    }
    let client = match setup_new_client(state, api_id_num, &api_hash, Some(phone.clone())).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match tokio::time::timeout(
        Duration::from_secs(30),
        client.request_login_code(&phone, &api_hash),
    ).await {
        Ok(Ok(token)) => {
            if let Ok(mut setup) = state.setup.lock() {
                setup.awaiting_code = true;
                setup.phone = Some(phone);
                setup.login_token = Some(token);
            }
            state.log("INFO", "[setup] code sent");
            Response::json(200, &json!({"success": true, "message": "Code sent to Telegram"}))
        }
        // Original: FloodWait -> 400 "Too many attempts. Wait {s} seconds."
        Ok(Err(e)) => send_code_error(&e.to_string()),
        Err(_) => Response::legacy_error(504, "Telegram did not answer in time"),
    }
}

async fn handle_setup_verify_code(req: &Request, state: &WebState) -> Response {
    let data = match body_json_legacy(req) { Ok(v) => v, Err(r) => return r };
    let code = str_field(&data, &["code"]).unwrap_or("").trim().to_string();
    let password = str_field(&data, &["password"]).map(|s| s.to_string());
    if code.is_empty() && password.is_none() {
        return Response::legacy_error(400, "Code is required");
    }
    if !code.is_empty() && !code.chars().all(|c| c.is_ascii_digit()) {
        return Response::legacy_error(400, "Invalid code format");
    }
    // Take the pending tokens out; put them back if 2FA is still needed.
    let (client, login_token, password_token, awaiting_2fa, awaiting_qr) = {
        let mut setup = match state.setup.lock() {
            Ok(s) => s,
            Err(_) => return Response::legacy_error(500, "setup state poisoned"),
        };
        (setup.client.clone(), setup.login_token.take(),
         setup.password_token.take(), setup.awaiting_2fa, setup.awaiting_qr)
    };
    let Some(client) = client else {
        return Response::legacy_error(400, "No active session - please go back to step 1");
    };
    if awaiting_qr && !awaiting_2fa {
        return Response::legacy_error(400, "Use QR code to login");
    }
    if awaiting_2fa && code.is_empty() {
        let Some(password) = password else {
            if let Ok(mut setup) = state.setup.lock() {
                setup.password_token = password_token;
            }
            return Response::legacy_error(400, "Password is required");
        };
        let Some(token) = password_token else {
            return Response::legacy_error(400, "No 2FA session, restart setup");
        };
        return match client.check_password(token, &password).await {
            Ok(user) => {
                let phone = user.phone().map(|s| format!("+{}", s.trim_start_matches('+')))
                    .or_else(|| user.username().map(|s| s.to_string()));
                finish_setup(state, phone)
            }
            Err(grammers_client::SignInError::InvalidPassword(token)) => {
                if let Ok(mut setup) = state.setup.lock() {
                    setup.password_token = Some(token);
                }
                Response::legacy_error(400, "Incorrect 2FA password")
            }
            Err(e) => verify_code_error(&e.to_string()),
        };
    }
    let Some(token) = login_token else {
        return Response::legacy_error(400, "No pending code request - go back and request a new one");
    };
    match client.sign_in(&token, &code).await {
        Ok(user) => {
            let phone = user.phone().map(|s| format!("+{}", s.trim_start_matches('+')));
            finish_setup(state, phone)
        }
        Err(grammers_client::SignInError::PasswordRequired(token)) => {
            if let Some(password) = password {
                match client.check_password(token, &password).await {
                    Ok(user) => {
                        let phone = user.phone()
                            .map(|s| format!("+{}", s.trim_start_matches('+')));
                        if let Ok(mut setup) = state.setup.lock() {
                            setup.awaiting_2fa = true;
                        }
                        finish_setup(state, phone)
                    }
                    Err(grammers_client::SignInError::InvalidPassword(token)) => {
                        if let Ok(mut setup) = state.setup.lock() {
                            setup.awaiting_2fa = true;
                            setup.password_token = Some(token);
                        }
                        Response::legacy_error(400, "Incorrect 2FA password")
                    }
                    Err(e) => verify_code_error(&e.to_string()),
                }
            } else {
                if let Ok(mut setup) = state.setup.lock() {
                    setup.awaiting_2fa = true;
                    setup.awaiting_code = false;
                    setup.password_token = Some(token);
                }
                Response::json(200, &json!({"requires_2fa": true}))
            }
        }
        Err(grammers_client::SignInError::InvalidCode) => {
            if let Ok(mut setup) = state.setup.lock() {
                setup.login_token = Some(token);
            }
            Response::legacy_error(400, "Invalid code - please check and try again")
        }
        Err(e) => {
            if let Ok(mut setup) = state.setup.lock() {
                setup.login_token = Some(token);
            }
            verify_code_error(&e.to_string())
        }
    }
}

enum QrOutcome {
    /// Fresh token URL; `expired` only when the previous token was
    /// rejected as expired/invalid (original), not on every poll —
    /// ExportLoginToken rotates the token, so comparing URLs made
    /// the frontend redraw the QR on every poll.
    Url { qr_url: String, expired: bool },
    Response(Response),
}

async fn qr_finish(state: &WebState, client: &grammers_client::Client) -> Response {
    // complete_login analogue: fill update state, then phone/username
    // for the config (original fallback chain, finish_setup adds
    // "+unknown" if both are missing).
    let _ = client.invoke(&grammers_tl_types::functions::updates::GetState {}).await;
    let phone = match client.get_me().await {
        Ok(me) => me.phone().map(|v| format!("+{}", v.trim_start_matches('+')))
            .or_else(|| me.username().map(|v| v.to_string())),
        Err(_) => None,
    };
    finish_setup(state, phone)
}

async fn qr_export(state: &WebState) -> QrOutcome {
    use grammers_tl_types::enums::auth::LoginToken;
    let (client, session, api_id, api_hash) = {
        let setup = match state.setup.lock() {
            Ok(s) => s,
            Err(_) => return QrOutcome::Response(
                Response::legacy_error(500, "setup state poisoned")),
        };
        (setup.client.clone(), setup.session.clone(),
         setup.api_id, setup.api_hash.clone())
    };
    let Some(client) = client else {
        return QrOutcome::Response(
            Response::legacy_error(400, "No active QR login session"));
    };
    let export = |client: grammers_client::Client| {
        let api_hash = api_hash.clone();
        async move {
            client.invoke(&grammers_tl_types::functions::auth::ExportLoginToken {
                api_id: api_id as i32,
                api_hash,
                except_ids: vec![],
            }).await
        }
    };
    let mut expired = false;
    let result = match export(client.clone()).await {
        Err(e) => {
            let msg = e.to_string();
            let low = msg.to_ascii_lowercase();
            if low.contains("expired") || low.contains("invalid") {
                // Original: regenerate once and report qr_expired.
                expired = true;
                export(client.clone()).await
            } else {
                Err(e)
            }
        }
        ok => ok,
    };
    match result {
        Ok(LoginToken::Token(t)) => QrOutcome::Url {
            qr_url: format!("tg://login?token={}", b64url_nopad(&t.token)),
            expired,
        },
        Ok(LoginToken::MigrateTo(t)) => {
            // Original _switch_dc(dc_id) BEFORE ImportLoginToken: the
            // session's home DC must move, otherwise the copied
            // session starts on the old DC and get_me hits
            // USER_MIGRATE. invoke_in_dc alone did not switch it.
            state.log("INFO", format!("[setup] Token migrated to DC {}", t.dc_id));
            if let Some(session) = &session {
                use grammers_session::Session as _;
                let _ = session.set_home_dc_id(t.dc_id).await;
            }
            match client.invoke(
                &grammers_tl_types::functions::auth::ImportLoginToken { token: t.token },
            ).await {
                Ok(LoginToken::Success(_)) => {
                    QrOutcome::Response(qr_finish(state, &client).await)
                }
                Ok(LoginToken::Token(t2)) => QrOutcome::Url {
                    qr_url: format!("tg://login?token={}", b64url_nopad(&t2.token)),
                    expired,
                },
                Ok(_) => QrOutcome::Response(Response::json(200,
                    &json!({"success": true, "waiting": true,
                            "message": "Waiting for QR scan…"}))),
                Err(e) if e.to_string().contains("SESSION_PASSWORD_NEEDED") => {
                    QrOutcome::Response(qr_needs_2fa(state, &client).await)
                }
                Err(e) => QrOutcome::Response(
                    Response::legacy_error(400, &friendly_error(&e.to_string()))),
            }
        }
        Ok(LoginToken::Success(_)) => {
            QrOutcome::Response(qr_finish(state, &client).await)
        }
        Err(e) if e.to_string().contains("SESSION_PASSWORD_NEEDED") => {
            QrOutcome::Response(qr_needs_2fa(state, &client).await)
        }
        Err(e) => QrOutcome::Response(
            Response::legacy_error(400, &friendly_error(&e.to_string()))),
    }
}

/// QR scanned but the account has 2FA: fetch the password token so
/// verify_code can finish with the password (original requires_2fa flow).
async fn qr_needs_2fa(state: &WebState, client: &grammers_client::Client) -> Response {
    match client.invoke(&grammers_tl_types::functions::account::GetPassword {}).await {
        Ok(password) => {
            let password: grammers_tl_types::types::account::Password = password.into();
            if let Ok(mut setup) = state.setup.lock() {
                setup.awaiting_2fa = true;
                setup.awaiting_qr = true;
                setup.password_token =
                    Some(grammers_client::client::PasswordToken::new(password));
            }
            Response::json(200, &json!({"requires_2fa": true}))
        }
        Err(e) => Response::legacy_error(400, &friendly_error(&e.to_string())),
    }
}

async fn handle_setup_qr(req: &Request, state: &WebState, poll: bool) -> Response {
    if !poll {
        let data = match body_json_legacy(req) { Ok(v) => v, Err(r) => return r };
        let api_id = data.get("api_id").cloned().unwrap_or(Value::Null);
        let api_id_num = api_id_value(&api_id).unwrap_or(0);
        if api_id_num <= 0 { return Response::legacy_error(400, "API ID must be a number"); }
        let Some(api_hash) = str_field(&data, &["api_hash"]).map(|s| s.trim().to_string()) else {
            return Response::legacy_error(400, "API Hash is required");
        };
        // No config write here either: finish_setup persists creds
        // only after the QR login actually succeeds.
        if let Err(r) = setup_new_client(state, api_id_num, &api_hash, None).await {
            return r;
        }
        return match qr_export(state).await {
            QrOutcome::Url { qr_url, .. } => {
                if let Ok(mut setup) = state.setup.lock() {
                    setup.awaiting_qr = true;
                    setup.qr_url = Some(qr_url.clone());
                }
                Response::json(200, &json!({
                    "success": true, "qr_url": qr_url,
                    "message": "Scan QR code with your Telegram app",
                }))
            }
            QrOutcome::Response(r) => r,
        };
    }
    // Poll: re-export; success / migrate / 2FA are handled inside. A
    // fresh token alone means still waiting (original); qr_expired
    // is reported only when the old token was rejected.
    match qr_export(state).await {
        QrOutcome::Url { qr_url, expired } => {
            if let Ok(mut setup) = state.setup.lock() {
                setup.qr_url = Some(qr_url.clone());
            }
            if expired {
                Response::json(200, &json!({
                    "success": true, "qr_url": qr_url, "qr_expired": true,
                    "message": "QR code expired, showing new one",
                }))
            } else {
                Response::json(200, &json!({
                    "success": true, "waiting": true, "message": "Waiting for QR scan…",
                }))
            }
        }
        QrOutcome::Response(r) => r,
    }
}

/// Rename a session file and its sqlite sidecars onto the target
/// (original _rename_session renames both files; copy+sleep lost
/// -wal/-shm and raced the still-open pool). Cross-device rename
/// falls back to copy. Target sidecars are removed first so a stale
/// wal cannot be replayed over the fresh session.
fn move_session_files(from: &str, to: &str) -> bool {
    if from == to { return Path::new(to).exists(); }
    let mut moved = false;
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let src = format!("{from}{suffix}");
        let dst = format!("{to}{suffix}");
        if !Path::new(&src).exists() {
            if !suffix.is_empty() { let _ = std::fs::remove_file(&dst); }
            continue;
        }
        let _ = std::fs::remove_file(&dst);
        let ok = std::fs::rename(&src, &dst).is_ok()
            || std::fs::copy(&src, &dst).map(|_| {
                let _ = std::fs::remove_file(&src);
            }).is_ok();
        if ok {
            lock_file(Path::new(&dst));
            if suffix.is_empty() { moved = true; }
        }
    }
    moved
}

async fn handle_setup_complete(state: &WebState) -> Response {
    let config = read_config();
    if !config_is_configured(&config) {
        return Response::legacy_error(400, "Setup is not complete: api_id/api_hash/phone missing");
    }
    // Move the setup session onto rcub.session (original _rename_session).
    let client = state.setup.lock().ok().and_then(|mut s| {
        s.done = true;
        s.awaiting_code = false;
        s.awaiting_2fa = false;
        s.awaiting_qr = false;
        s.session = None;
        s.client.take()
    });
    if let Some(client) = client {
        client.disconnect();
        // Let the pool runner release the sqlite file before rename.
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    if Path::new(SETUP_SESSION).exists() {
        move_session_files(SETUP_SESSION, &session_path());
    }
    if !Path::new(&session_path()).exists() {
        return Response::legacy_error(400, "Setup is not complete: session missing");
    }
    lock_file(Path::new(&session_path()));
    // Any panel client cached over the old session is stale now.
    clear_telegram_client();
    state.log("INFO", "[setup] complete, session moved to rcub.session");
    // Wake main if it is blocked in run_setup_wizard_until_complete.
    state.signal_setup_complete();
    Response::json(200, &json!({"success": true, "message": "Kernel starting..."}))
}

fn handle_setup_prefill() -> Response {
    // Env creds count too (headless config may have no file at all).
    let config = read_config();
    if !config_path().exists() && config_api_id(&config).is_none() {
        return Response::json(200, &json!({"ok": false}));
    }
    Response::json(200, &json!({
        "ok": true,
        "api_id": config.get("api_id").cloned().unwrap_or(json!("")),
        "api_hash": "",
        "phone": redact(config.get("phone").and_then(|v| v.as_str()).unwrap_or(""), 2),
    }))
}

fn handle_setup_reset(state: &WebState) -> Response {
    // Disconnect first, then delete config + sessions (original
    // setup_reset; RCUB names: config_path() + session_path()).
    // Without this the reset left the login fully intact.
    if let Ok(mut setup) = state.setup.lock() {
        if let Some(client) = setup.client.take() {
            client.disconnect();
        }
        *setup = SetupState::default();
    }
    clear_telegram_client();
    let mut removed: Vec<String> = Vec::new();
    let mut targets: Vec<String> = vec![
        config_path().to_string_lossy().to_string(),
        session_path(),
        "user_session.session".into(),
        SETUP_SESSION.into(),
    ];
    let sidecars: Vec<String> = targets.iter().skip(1)
        .flat_map(|base| ["-journal", "-wal", "-shm"]
            .iter().map(move |suffix| format!("{base}{suffix}")))
        .collect();
    targets.extend(sidecars);
    for name in targets {
        if std::fs::remove_file(&name).is_ok() { removed.push(name); }
    }
    state.log("INFO", format!("[setup] reset, removed {removed:?}"));
    Response::new(302, "text/html; charset=utf-8", Vec::new())
        .with_header("Location", "/".into())
}

fn handle_bot_status(state: &WebState) -> Response {
    let config = read_config();
    let has_token = config.get("inline_bot_token")
        .and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false);
    Response::json(200, &json!({
        "success": true,
        "configured": has_token,
        "username": config.get("inline_bot_username").cloned().unwrap_or(Value::Null),
        "running": state.bot_running.lock().map(|r| *r).unwrap_or(false),
    }))
}

/// Bot API getMe via curl (no HTTP client crate in the panel).
fn valid_bot_token(token: &str) -> bool {
    let Some((id, secret)) = token.split_once(':') else { return false };
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
        && secret.len() >= 30
        && secret.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

async fn bot_get_me(token: &str) -> Result<Value, String> {
    if !valid_bot_token(token) {
        return Err("Invalid bot token".into());
    }
    // Token goes through curl's stdin config, never argv (visible
    // in the process list) and never as a manipulable URL path.
    let mut child = tokio::process::Command::new("curl")
        .args(["-q", "-fsS", "--proto", "=https", "--max-time", "15",
               "--config", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt as _;
        let cfg = format!("url = \"https://api.telegram.org/bot{token}/getMe\"\n");
        let _ = stdin.write_all(cfg.as_bytes()).await;
    }
    let out = child.wait_with_output().await.map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Invalid bot token".into());
    }
    let value: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    if value.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        return Err("Invalid bot token".into());
    }
    Ok(value.get("result").cloned().unwrap_or(Value::Null))
}

async fn handle_bot_token(req: &Request, save: bool) -> Response {
    let data = match body_json_legacy(req) { Ok(v) => v, Err(r) => return r };
    let Some(token) = str_field(&data, &["token", "bot_token"]).map(|s| s.to_string()) else {
        return Response::legacy_error(400, "Token is required");
    };
    if !valid_bot_token(&token) {
        return Response::legacy_error(400, "Invalid bot token format");
    }
    let me = match bot_get_me(&token).await {
        Ok(me) => me,
        Err(e) => return Response::legacy_error(400, &e),
    };
    let username = me.get("username").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if save {
        let patch: Map<String, Value> = [
            ("inline_bot_token".into(), json!(token)),
            ("inline_bot_username".into(), json!(username)),
        ].into_iter().collect();
        return match merge_config(&patch) {
            Ok(_) => Response::json(200, &json!({
                "success": true, "message": "Token saved to config.",
                "username": username, "bot": me})),
            Err(e) => Response::legacy_error(500, &format!("Failed to save token: {e}")),
        };
    }
    Response::json(200, &json!({
        "success": true, "username": username, "bot": me,
        "message": "Bot token is valid",
    }))
}

async fn handle_bot_start(state: &Arc<WebState>) -> Response {
    // The main process already polls this bot for forms; a second
    // poller from the panel would steal half the inline queries.
    // Panel start is only for setup mode without the main poller.
    if std::env::var_os("RCUB_WEB_BOT_POLLER").is_none() {
        return Response::json(200, &json!({
            "success": true,
            "message": "Inline bot is polled by the main process",
        }));
    }
    let config = read_config();
    let Some(token) = config.get("inline_bot_token")
        .and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string())
    else {
        return Response::legacy_error(400, "Bot token is not configured");
    };
    {
        let mut running = match state.bot_running.lock() {
            Ok(r) => r,
            Err(_) => return Response::legacy_error(500, "bot state poisoned"),
        };
        if *running {
            return Response::json(200, &json!({"success": true, "message": "Bot already running"}));
        }
        *running = true;
    }
    let username = config.get("inline_bot_username")
        .and_then(|v| v.as_str()).map(|s| s.to_string());
    let state = Arc::clone(state);
    tokio::spawn(async move {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<crate::inline::InlineEvent>();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                println!(" [web] inline bot event: {ev:?}");
            }
        });
        let _ = crate::inline::run_inline_bot(token, username, tx).await;
        if let Ok(mut running) = state.bot_running.lock() {
            *running = false;
        }
    });
    Response::json(200, &json!({"success": true, "message": "Inline bot starting"}))
}

/// api_bot_auto_create: BotFather dialogue over the panel/setup client
/// (/newbot -> name -> username -> token, then /setinline +
/// /setinlinefeedback), token+username saved to config like the original.
async fn handle_bot_auto_create(state: &Arc<WebState>) -> Response {
    let setup_client = state.setup.lock().ok().and_then(|s| s.client.clone());
    let client = match setup_client {
        Some(c) => c,
        None => match tg_client().await {
            Ok(c) => c,
            Err(_) => return Response::legacy_error(400, "No client available"),
        },
    };
    let (father, _) = match resolve_chat(&client, &json!("@BotFather")).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    async fn wait_reply(
        client: &grammers_client::Client,
        father: grammers_session::types::PeerRef,
        after_id: i32,
    ) -> Option<String> {
        for _ in 0..30 {
            tokio::time::sleep(Duration::from_millis(700)).await;
            let mut iter = client.iter_messages(father).limit(5);
            while let Ok(Some(msg)) = iter.next().await {
                if msg.id() > after_id && !msg.outgoing() {
                    return Some(msg.text().to_string());
                }
            }
        }
        None
    }
    async fn say(
        client: &grammers_client::Client,
        father: grammers_session::types::PeerRef,
        text: &str,
    ) -> Result<String, Response> {
        let sent = client.send_message(father, text).await
            .map_err(|e| tg_error("BOTFATHER_FAILED", e))?;
        wait_reply(client, father, sent.id()).await
            .ok_or_else(|| Response::legacy_error(504, "BotFather did not answer"))
    }
    let reply = match say(&client, father, "/newbot").await {
        Ok(r) => r,
        Err(r) => return r,
    };
    if reply.to_lowercase().contains("too many") || reply.contains("20 bots") {
        return Response::json(400, &json!({"error": "BOT_LIMIT", "manual": true}));
    }
    if let Err(r) = say(&client, father, "RCUB Inline").await {
        return r;
    }
    let suffix: String = generate_token().chars()
        .filter(|c| c.is_ascii_alphanumeric()).take(8)
        .collect::<String>().to_ascii_lowercase();
    let username = format!("rcub_{suffix}_bot");
    let reply = match say(&client, father, &username).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    let token = reply.split_whitespace().find_map(|word| {
        let word = word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != ':' && c != '-' && c != '_');
        let (id, secret) = word.split_once(':')?;
        (id.chars().all(|c| c.is_ascii_digit()) && id.len() >= 8 && secret.len() >= 30)
            .then(|| word.to_string())
    });
    let Some(token) = token else {
        return Response::json(400, &json!({
            "error": format!("BotFather did not return a token: {}", reply.chars().take(200).collect::<String>()),
            "manual": true,
        }));
    };
    // Configure inline mode (best effort, like provision configure=True).
    let _ = say(&client, father, "/setinline").await;
    let _ = say(&client, father, &format!("@{username}")).await;
    let _ = say(&client, father, "query").await;
    let _ = say(&client, father, "/setinlinefeedback").await;
    let _ = say(&client, father, &format!("@{username}")).await;
    let _ = say(&client, father, "Enabled").await;
    let patch: Map<String, Value> = [
        ("inline_bot_token".into(), json!(token)),
        ("inline_bot_username".into(), json!(username)),
    ].into_iter().collect();
    if let Err(e) = merge_config(&patch) {
        return Response::legacy_error(500, &format!("Failed to save config: {e}"));
    }
    Response::json(200, &json!({
        "success": true,
        "token": token,
        "username": username,
        "message": format!("Bot @{username} created! Token saved."),
    }))
}

fn handle_auth_login(req: &Request, state: &WebState) -> Response {
    let data = match body_json_legacy(req) { Ok(v) => v, Err(r) => return r };
    let Some(token) = str_field(&data, &["token"]) else {
        return Response::legacy_error(400, "Token is required");
    };
    let ok = state.auth.read().map(|a| a.check_token(token)).unwrap_or(false);
    if !ok { return unauthorized(); }
    Response::json(200, &json!({"success": true}))
        .with_header("Set-Cookie", session_cookie(token))
}

fn session_cookie(token: &str) -> String {
    format!("{COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000")
}

fn handle_auth_generate(state: &WebState) -> Response {
    let token = generate_token();
    let mut config = read_config_raw();
    if let Some(obj) = config.as_object_mut() {
        obj.remove("web_panel_token");
        obj.insert("web_panel_token_hash".into(), json!(hash_token(&token)));
    }
    if let Err(e) = write_config(&config) {
        return Response::legacy_error(500, &format!("Failed to save config: {e}"));
    }
    if let Ok(mut auth) = state.auth.write() { *auth = Auth::from_token(Some(&token)); }
    state.log("INFO", "web panel token regenerated");
    // Original returns only token_preview; the full token is included once
    // here because otherwise the generated credential is unusable.
    Response::json(200, &json!({
        "success": true,
        "token": token,
        "token_preview": redact(&token, 4),
        "message": "New token generated and saved to config.json",
    }))
}

// ---------------------------------------------------------------------------
// api_extender built-ins (plugins/api_extender, prefix + /v1 alias).
// Kernel state is backed by config.json / modules_loaded / commands.json.
// ---------------------------------------------------------------------------

const EXT_ROUTES: &[(&str, &str)] = &[
    ("GET", "/health"), ("GET", "/meta"), ("GET", "/locale"), ("GET", "/routes"),
    ("GET", "/commands"), ("GET", "/modules"),
    ("GET", "/aliases"), ("POST", "/aliases"), ("DELETE", "/aliases/{alias}"),
    ("GET", "/prefix"), ("POST", "/prefix"),
    ("GET", "/config"), ("POST", "/config"),
    ("GET", "/module_configs"),
    ("GET", "/module_config"), ("POST", "/module_config"), ("DELETE", "/module_config"),
    ("GET", "/module_config/key"), ("POST", "/module_config/key"),
    ("DELETE", "/module_config/key"),
];

const TELEGRAM_ROUTES: &[(&str, &str)] = &[
    ("POST", "/send_message"), ("POST", "/edit_message"), ("POST", "/delete_messages"),
    ("GET", "/get_me"), ("GET", "/get_messages"), ("POST", "/get_messages"),
    ("GET", "/get_unread_messages"), ("POST", "/create_chat"), ("POST", "/delete_chat"),
    ("POST", "/run_command"), ("POST", "/exec_telegram"),
    ("POST", "/download_media"), ("POST", "/click_button"),
];

fn all_routes(config: &Value) -> Vec<Value> {
    let prefix = ext_prefix(config);
    let mut routes: Vec<Value> = [
        ("GET", "/"), ("GET", "/status"), ("GET", "/bot"), ("GET", "/setup/reset"),
        ("POST", "/api/setup/send_code"), ("POST", "/api/setup/verify_code"),
        ("POST", "/api/setup/qr_login"), ("POST", "/api/setup/qr_poll"),
        ("GET", "/api/setup/state"), ("POST", "/api/setup/complete"),
        ("GET", "/api/setup/prefill"), ("GET", "/api/status"),
        ("GET", "/api/config"), ("POST", "/api/config"),
        ("GET", "/api/modules"), ("GET", "/api/logs"), ("GET", "/api/plugins"),
        ("GET", "/api/bot/status"), ("POST", "/api/bot/verify_token"),
        ("POST", "/api/bot/save_token"), ("POST", "/api/bot/start"),
        ("POST", "/api/bot/auto_create"), ("GET", "/api/auth/status"),
        ("POST", "/api/auth/login"), ("POST", "/api/auth/logout"),
        ("POST", "/api/auth/generate_token"), ("GET", "/static/{path}"),
    ].iter().map(|(m, p)| json!({"method": m, "path": p})).collect();
    for (m, p) in EXT_ROUTES.iter().chain(TELEGRAM_ROUTES.iter()) {
        routes.push(json!({"method": m, "path": format!("{prefix}{p}")}));
        routes.push(json!({"method": m, "path": format!("{prefix}/v1{p}")}));
    }
    routes.extend(ext_custom_routes());
    routes.sort_by(|a, b| (a["path"].as_str(), a["method"].as_str())
        .cmp(&(b["path"].as_str(), b["method"].as_str())));
    routes
}

fn module_configs(config: &Value) -> Map<String, Value> {
    config.get("module_configs").and_then(|v| v.as_object()).cloned().unwrap_or_default()
}

fn save_module_configs(configs: Map<String, Value>) -> io::Result<()> {
    let patch: Map<String, Value> =
        [("module_configs".into(), Value::Object(configs))].into_iter().collect();
    merge_config(&patch).map(|_| ())
}

/// `rest` is the path after the extender prefix (and optional /v1).
fn handle_extender(req: &Request, state: &WebState, rest: &str) -> Response {
    let config = read_config();
    let prefix = config.get("command_prefix").and_then(|v| v.as_str()).unwrap_or(".");
    match (req.method.as_str(), rest) {
        ("GET", "/health") => Response::success(json!({
            "service": "mcub-web-api-extender",
            "time": now_unix(),
            "prefix": prefix,
            "api_prefix": ext_prefix(&config),
        }), None),
        ("GET", "/meta") => Response::success(json!({
            "version": VERSION,
            "uptime": state.started.elapsed().as_secs_f64(),
            "modules_count": list_modules().len(),
            "commands_count": list_commands(&config).len(),
            "aliases_count": config.get("aliases").and_then(|v| v.as_object())
                .map(|o| o.len()).unwrap_or(0),
        }), None),
        ("GET", "/locale") => Response::success(json!({
            "locale": config.get("language").and_then(|v| v.as_str())
                .filter(|s| !s.is_empty()).unwrap_or("ru"),
        }), None),
        ("GET", "/routes") => {
            let (page, page_size) = pagination(req);
            let (items, meta) = paginate(all_routes(&config), page, page_size);
            Response::success(json!(items), Some(meta))
        }
        ("GET", "/commands") => {
            let detailed = matches!(req.query_get("detailed"),
                Some("1") | Some("true") | Some("yes") | Some("on"));
            let commands = list_commands(&config);
            let items: Vec<Value> = if detailed { commands } else {
                commands.iter().map(|c| c["name"].clone()).collect()
            };
            let (page, page_size) = pagination(req);
            let (items, mut meta) = paginate(items, page, page_size);
            if let Some(obj) = meta.as_object_mut() {
                obj.insert("prefix".into(), json!(prefix));
                obj.insert("detailed".into(), json!(detailed));
            }
            Response::success(json!(items), Some(meta))
        }
        ("GET", "/modules") => {
            let names: Vec<Value> = list_modules().iter().map(|m| m["name"].clone()).collect();
            let (page, page_size) = pagination(req);
            let (items, meta) = paginate(names, page, page_size);
            Response::success(json!(items), Some(meta))
        }
        ("GET", "/aliases") => {
            let aliases = config.get("aliases").and_then(|v| v.as_object())
                .cloned().unwrap_or_default();
            let sorted: BTreeMap<String, Value> = aliases.into_iter().collect();
            let items: Vec<Value> = sorted.iter()
                .map(|(k, v)| json!([k, v])).collect();
            let (page, page_size) = pagination(req);
            let (items, meta) = paginate(items, page, page_size);
            let page_map: Map<String, Value> = items.iter().filter_map(|pair| {
                let arr = pair.as_array()?;
                Some((arr[0].as_str()?.to_string(), arr[1].clone()))
            }).collect();
            Response::success(Value::Object(page_map), Some(meta))
        }
        ("POST", "/aliases") => {
            let data = match body_json(req) { Ok(v) => v, Err(r) => return r };
            let alias = str_field(&data, &["alias"]).unwrap_or("").trim();
            let command = str_field(&data, &["command"]).unwrap_or("").trim();
            if alias.is_empty() || command.is_empty() {
                return Response::api_error_details(400, error_code::MISSING_FIELD,
                    "Fields 'alias' and 'command' are required",
                    json!([{"field": "alias", "message": "Alias cannot be empty"},
                           {"field": "command", "message": "Command cannot be empty"}]));
            }
            let command_name = command.split_whitespace().next().unwrap_or("");
            let commands = list_commands(&config);
            if !commands.is_empty()
                && !commands.iter().any(|c| c["name"].as_str() == Some(command_name)) {
                return Response::api_error(404, error_code::COMMAND_NOT_FOUND,
                    &format!("Command '{command_name}' not found"));
            }
            let mut aliases = config.get("aliases").and_then(|v| v.as_object())
                .cloned().unwrap_or_default();
            aliases.insert(alias.into(), json!(command));
            let patch: Map<String, Value> =
                [("aliases".into(), Value::Object(aliases))].into_iter().collect();
            match merge_config(&patch) {
                Ok(_) => Response::success(json!({"alias": alias, "command": command}), None),
                Err(e) => Response::api_error(500, error_code::CONFIG_UNAVAILABLE, &e.to_string()),
            }
        }
        ("DELETE", _) if rest.starts_with("/aliases/") => {
            let alias = percent_decode(rest.trim_start_matches("/aliases/"), false);
            if alias.trim().is_empty() { return missing_field("alias"); }
            let mut aliases = config.get("aliases").and_then(|v| v.as_object())
                .cloned().unwrap_or_default();
            if aliases.remove(&alias).is_none() {
                return Response::api_error(404, error_code::ALIAS_NOT_FOUND,
                    &format!("Alias '{alias}' not found"));
            }
            let patch: Map<String, Value> =
                [("aliases".into(), Value::Object(aliases))].into_iter().collect();
            match merge_config(&patch) {
                Ok(_) => Response::success(json!({"deleted": alias}), None),
                Err(e) => Response::api_error(500, error_code::CONFIG_UNAVAILABLE, &e.to_string()),
            }
        }
        ("GET", "/prefix") => Response::success(json!({"prefix": prefix}), None),
        ("POST", "/prefix") => {
            let data = match body_json(req) { Ok(v) => v, Err(r) => return r };
            let Some(new_prefix) = str_field(&data, &["prefix"]).map(|s| s.trim()) else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                                           "Field 'prefix' is required");
            };
            // Explicit prefix change: mark base migrations done so
            // the v4 "w" rollback does not undo it on next boot.
            let patch: Map<String, Value> = [
                ("command_prefix".into(), json!(new_prefix)),
                ("prefix_base_v2".into(), json!(true)),
                ("prefix_base_v3".into(), json!(true)),
                ("prefix_base_v4".into(), json!(true)),
            ].into_iter().collect();
            match merge_config(&patch) {
                Ok(_) => Response::success(
                    json!({"old_prefix": prefix, "prefix": new_prefix}), None),
                Err(e) => Response::api_error(500, error_code::CONFIG_UNAVAILABLE, &e.to_string()),
            }
        }
        ("GET", "/config") => {
            let Some(key) = req.query_get("key").filter(|k| !k.trim().is_empty()) else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                                           "Query param 'key' is required");
            };
            match config.get(key) {
                Some(value) => Response::success(json!({
                    "key": key,
                    "value": if is_secret_key(key) { json!("***") } else { value.clone() },
                }), None),
                None => Response::api_error(404, error_code::CONFIG_KEY_NOT_FOUND,
                    &format!("Config key '{key}' not found")),
            }
        }
        ("POST", "/config") => {
            let data = match body_json(req) { Ok(v) => v, Err(r) => return r };
            let Some(key) = str_field(&data, &["key"]).map(|s| s.trim()) else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                                           "Field 'key' is required");
            };
            if is_forbidden_config_key(key) {
                return Response::api_error(403, error_code::CONFIG_KEY_FORBIDDEN,
                    &format!("Config key '{key}' is forbidden"));
            }
            let value = data.get("value").cloned().unwrap_or(Value::Null);
            let patch: Map<String, Value> =
                [(key.to_string(), value.clone())].into_iter().collect();
            match merge_config(&patch) {
                Ok(_) => Response::success(json!({"key": key, "value": value}), None),
                Err(e) => Response::api_error(500, error_code::CONFIG_UNAVAILABLE, &e.to_string()),
            }
        }
        ("GET", "/module_configs") => {
            let mut names: Vec<Value> = module_configs(&config).keys().map(|k| json!(k)).collect();
            names.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
            Response::success(json!({"modules": names}), None)
        }
        ("GET", "/module_config") => {
            let Some(module) = req.query_get("module").filter(|m| !m.trim().is_empty()) else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                                           "Query param 'module' is required");
            };
            match module_configs(&config).get(module) {
                Some(cfg) => Response::success(json!({"module": module, "config": cfg}), None),
                None => Response::api_error(404, error_code::CONFIG_KEY_NOT_FOUND,
                    &format!("Module config '{module}' not found")),
            }
        }
        ("POST", "/module_config") => {
            let data = match body_json(req) { Ok(v) => v, Err(r) => return r };
            let Some(module) = str_field(&data, &["module"]).map(|s| s.trim().to_string()) else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                                           "Field 'module' is required");
            };
            let mut configs = module_configs(&config);
            if let Some(updates) = data.get("updates") {
                let Some(updates) = updates.as_object() else {
                    return Response::api_error(400, error_code::INVALID_JSON,
                                               "Field 'updates' must be a dict");
                };
                let entry = configs.entry(module.clone())
                    .or_insert_with(|| json!({}));
                if let Some(obj) = entry.as_object_mut() {
                    for (k, v) in updates { obj.insert(k.clone(), v.clone()); }
                }
            } else if let Some(cfg) = data.get("config") {
                if !cfg.is_object() {
                    return Response::api_error(400, error_code::INVALID_JSON,
                                               "Field 'config' must be a dict");
                }
                configs.insert(module.clone(), cfg.clone());
            } else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                    "Field 'config' or 'updates' is required");
            }
            match save_module_configs(configs) {
                Ok(_) => Response::success(json!({"module": module, "ok": true}), None),
                Err(e) => Response::api_error(500, error_code::CONFIG_UNAVAILABLE, &e.to_string()),
            }
        }
        ("DELETE", "/module_config") => {
            let Some(module) = req.query_get("module").filter(|m| !m.trim().is_empty()) else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                                           "Query param 'module' is required");
            };
            let mut configs = module_configs(&config);
            let existed = configs.remove(module).is_some();
            match save_module_configs(configs) {
                Ok(_) => Response::success(json!({"module": module, "ok": existed}), None),
                Err(e) => Response::api_error(500, error_code::CONFIG_UNAVAILABLE, &e.to_string()),
            }
        }
        ("GET", "/module_config/key") => {
            let (Some(module), Some(key)) = (
                req.query_get("module").filter(|m| !m.trim().is_empty()),
                req.query_get("key").filter(|k| !k.trim().is_empty()),
            ) else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                    "Query params 'module' and 'key' are required");
            };
            match module_configs(&config).get(module).and_then(|c| c.get(key)) {
                Some(value) => Response::success(
                    json!({"module": module, "key": key, "value": value}), None),
                None => Response::api_error(404, error_code::CONFIG_KEY_NOT_FOUND,
                    &format!("Key '{key}' not found in module config '{module}'")),
            }
        }
        ("POST", "/module_config/key") => {
            let data = match body_json(req) { Ok(v) => v, Err(r) => return r };
            let (Some(module), Some(key)) = (
                str_field(&data, &["module"]).map(|s| s.trim().to_string()),
                str_field(&data, &["key"]).map(|s| s.trim().to_string()),
            ) else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                    "Fields 'module' and 'key' are required");
            };
            let Some(value) = data.get("value").cloned() else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                                           "Field 'value' is required");
            };
            let mut configs = module_configs(&config);
            let entry = configs.entry(module.clone()).or_insert_with(|| json!({}));
            if let Some(obj) = entry.as_object_mut() { obj.insert(key.clone(), value.clone()); }
            match save_module_configs(configs) {
                Ok(_) => Response::success(
                    json!({"module": module, "key": key, "value": value, "ok": true}), None),
                Err(e) => Response::api_error(500, error_code::CONFIG_UNAVAILABLE, &e.to_string()),
            }
        }
        ("DELETE", "/module_config/key") => {
            let (Some(module), Some(key)) = (
                req.query_get("module").filter(|m| !m.trim().is_empty()),
                req.query_get("key").filter(|k| !k.trim().is_empty()),
            ) else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                    "Query params 'module' and 'key' are required");
            };
            let mut configs = module_configs(&config);
            let existed = configs.get_mut(module)
                .and_then(|c| c.as_object_mut()).map(|o| o.remove(key).is_some())
                .unwrap_or(false);
            match save_module_configs(configs) {
                Ok(_) => Response::success(
                    json!({"module": module, "key": key, "ok": existed}), None),
                Err(e) => Response::api_error(500, error_code::CONFIG_UNAVAILABLE, &e.to_string()),
            }
        }
        _ => {
            let known = EXT_ROUTES.iter().any(|(_, p)| {
                *p == rest || (p.contains('{') && match_pattern(p, rest).is_some())
            });
            if known { method_not_allowed("GET, POST, DELETE") }
            else { Response::api_error(404, error_code::NOT_FOUND,
                &format!("Unknown api_extender route: {} {rest}", req.method)) }
        }
    }
}

// ---------------------------------------------------------------------------
// telegram_api serialization (plugins/telegram_api _serialize_message).
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SerializedMessage {
    pub id: Option<i64>,
    pub chat_id: Option<Value>,
    pub sender_id: Option<Value>,
    pub text: String,
    pub date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub buttons: Vec<Value>,
}

/// `_serialize_message` over an already-JSON message description.
pub fn serialize_message(msg: &Value) -> SerializedMessage {
    let mut out = SerializedMessage {
        id: msg.get("id").and_then(|v| v.as_i64()),
        chat_id: msg.get("chat_id").cloned(),
        sender_id: msg.get("sender_id").cloned(),
        text: msg.get("raw_text").or_else(|| msg.get("text"))
            .and_then(|v| v.as_str()).unwrap_or("").to_string(),
        date: msg.get("date").map(|v| v.as_str().map(|s| s.to_string())
            .unwrap_or_else(|| v.to_string())).unwrap_or_default(),
        ..Default::default()
    };
    if let Some(reply_id) = msg.get("reply_to").and_then(|r| {
        r.get("reply_to_msg_id").or_else(|| r.get("id")).cloned()
    }) {
        if !reply_id.is_null() { out.reply_to = Some(json!({"id": reply_id})); }
    }
    if let Some(media) = msg.get("media").filter(|m| !m.is_null()) {
        let raw_type = media.get("type").and_then(|v| v.as_str()).unwrap_or("media");
        if raw_type != "webpage" && raw_type != "MessageMediaWebPage" {
            let mtype = raw_type.trim_start_matches("MessageMedia").to_ascii_lowercase();
            let mut info = Map::new();
            info.insert("type".into(), json!(if mtype.is_empty() { "media" } else { &mtype }));
            if let Some(file) = msg.get("file") {
                for key in ["name", "mime_type", "size"] {
                    if let Some(v) = file.get(key).filter(|v| !v.is_null()) {
                        info.insert(key.into(), v.clone());
                    }
                }
            }
            out.media = Some(Value::Object(info));
        }
    }
    if let Some(rows) = msg.get("buttons").and_then(|v| v.as_array()) {
        let style = if msg.get("reply_markup").and_then(|v| v.as_str())
            .map(|s| s.contains("Inline")).unwrap_or(true) { "inline" } else { "reply" };
        let mut index = 0;
        for row in rows {
            let cells: Vec<&Value> = match row.as_array() {
                Some(cells) => cells.iter().collect(),
                None => vec![row],
            };
            for cell in cells {
                if !cell.is_null() {
                    out.buttons.push(json!({
                        "index": index,
                        "text": cell.get("text").and_then(|v| v.as_str()).unwrap_or(""),
                        "style": style,
                    }));
                }
                index += 1;
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// telegram_api (plugins/telegram_api): real MTProto via the panel client.
// Chat addressing follows the original: "me"/"self", numeric Bot-API dialog
// id, @username / t.me link / bare username.
// ---------------------------------------------------------------------------

type TgPeer = (grammers_session::types::PeerRef, Option<grammers_client::peer::Peer>);

pub fn parse_chat_ref(chat: &Value) -> Result<ChatRef, String> {
    if let Some(id) = chat.as_i64() {
        return Ok(ChatRef::Id(id));
    }
    let text = chat.as_str().map(|s| s.trim().to_string()).unwrap_or_default();
    if text.eq_ignore_ascii_case("me") || text.eq_ignore_ascii_case("self") {
        return Ok(ChatRef::Me);
    }
    if let Ok(id) = text.parse::<i64>() {
        return Ok(ChatRef::Id(id));
    }
    match crate::system::normalize_username(&text) {
        Some(username) => Ok(ChatRef::Username(username)),
        // Invalid username format: no resolveUsername RPC, clean
        // Telethon-style error.
        None => Err(crate::loader::cannot_find_entity(&text)),
    }
}

#[derive(Debug, PartialEq)]
pub enum ChatRef {
    Me,
    Id(i64),
    Username(String),
}

async fn resolve_chat(
    client: &grammers_client::Client,
    chat: &Value,
) -> Result<TgPeer, Response> {
    let peer = match parse_chat_ref(chat) {
        Ok(ChatRef::Me) => {
            let me = client.get_me().await.map_err(|e| tg_error("GET_ME_FAILED", e))?;
            grammers_client::peer::Peer::User(me)
        }
        Ok(ChatRef::Username(username)) => {
            match client.resolve_username(&username).await {
                Ok(Some(peer)) => peer,
                Ok(None) => {
                    return Err(Response::api_error(404, "PEER_NOT_FOUND",
                        &format!("Username @{username} not found")));
                }
                Err(e) => return Err(tg_error("RESOLVE_FAILED", e)),
            }
        }
        Ok(ChatRef::Id(id)) => {
            let Some(peer_id) = grammers_session::types::PeerId::from_bot_api_dialog_id(id)
            else {
                return Err(Response::api_error(400, error_code::INVALID_FIELD,
                    &format!("Invalid chat id: {id}")));
            };
            let ambient = peer_id.to_ambient_ref();
            // resolve_peer fills the access hash from session/server when
            // possible; fall back to the ambient ref (contacts/bots).
            match client.resolve_peer(ambient).await {
                Ok(peer) => peer,
                Err(_) => return Ok((ambient, None)),
            }
        }
        Err(e) => return Err(Response::api_error(400, error_code::INVALID_FIELD, &e)),
    };
    let peer_ref = match peer.to_ref().await {
        Ok(Some(r)) => r,
        _ => peer.id().to_ambient_ref(),
    };
    Ok((peer_ref, Some(peer)))
}

fn serialize_tg_message(msg: &grammers_client::message::Message) -> Value {
    use grammers_tl_types::enums as tl;
    let mut media = Value::Null;
    let mut file = json!({});
    if let tl::Message::Message(raw) = &msg.raw {
        if let Some(m) = &raw.media {
            let kind = match m {
                tl::MessageMedia::Photo(_) => "photo",
                tl::MessageMedia::Document(_) => "document",
                tl::MessageMedia::Geo(_) | tl::MessageMedia::GeoLive(_) => "geo",
                tl::MessageMedia::Contact(_) => "contact",
                tl::MessageMedia::Venue(_) => "venue",
                tl::MessageMedia::Game(_) => "game",
                tl::MessageMedia::Invoice(_) => "invoice",
                tl::MessageMedia::Poll(_) => "poll",
                tl::MessageMedia::Dice(_) => "dice",
                tl::MessageMedia::Story(_) => "story",
                tl::MessageMedia::WebPage(_) => "webpage",
                tl::MessageMedia::Empty => "empty",
                _ => "media",
            };
            if kind != "webpage" && kind != "empty" {
                media = json!({"type": kind});
            }
            if let tl::MessageMedia::Document(doc) = m {
                if let Some(tl::Document::Document(d)) = &doc.document {
                    let name = d.attributes.iter().find_map(|a| match a {
                        tl::DocumentAttribute::Filename(f) => Some(f.file_name.clone()),
                        _ => None,
                    });
                    file = json!({"name": name, "mime_type": d.mime_type, "size": d.size});
                }
            }
        }
    }
    let mut buttons: Vec<Value> = Vec::new();
    let mut style = "inline";
    match msg.reply_markup() {
        Some(tl::ReplyMarkup::ReplyInlineMarkup(markup)) => {
            for row in &markup.rows {
                let tl::KeyboardInlineButtonRow::Row(row) = row;
                let mut cells = Vec::new();
                for button in &row.buttons {
                    let tl::KeyboardInlineButton::Button(button) = button;
                    cells.push(json!({"text": button.text}));
                }
                buttons.push(Value::Array(cells));
            }
        }
        Some(tl::ReplyMarkup::ReplyKeyboardMarkup(markup)) => {
            style = "reply";
            for row in &markup.rows {
                let tl::KeyboardButtonRow::Row(row) = row;
                let mut cells = Vec::new();
                for button in &row.buttons {
                    let tl::KeyboardButton::Button(button) = button;
                    cells.push(json!({"text": button.text}));
                }
                buttons.push(Value::Array(cells));
            }
        }
        _ => {}
    }
    let value = json!({
        "id": msg.id(),
        "chat_id": msg.peer_id().bot_api_dialog_id(),
        "sender_id": msg.sender_id().and_then(|id| id.bot_api_dialog_id()),
        "raw_text": msg.text(),
        "date": msg.date().to_string(),
        "reply_to": {"id": msg.reply_to_message_id()},
        "media": media,
        "file": file,
        "buttons": buttons,
        "reply_markup": if style == "inline" { "Inline" } else { "Reply" },
    });
    serde_json::to_value(serialize_message(&value)).unwrap_or(Value::Null)
}

fn chat_field(data: &Value) -> Option<Value> {
    ["chat", "peer", "entity", "chat_id"].iter()
        .find_map(|n| data.get(n).cloned())
        .filter(|v| !v.is_null() && v.as_str().map(|s| !s.is_empty()).unwrap_or(true))
}

#[derive(Debug, PartialEq)]
enum ParseMode { Html, Markdown, None, Auto }

/// telegram_api parse_mode: absent/auto = Telethon client default
/// (auto-detect), JSON null / "none" = no parsing, "html",
/// "markdown"/"md". Unknown strings fall back to auto.
fn parse_mode_of(data: &Value) -> ParseMode {
    match data.get("parse_mode") {
        None => ParseMode::Auto,
        Some(Value::Null) => ParseMode::None,
        Some(Value::String(v)) => match v.trim().to_ascii_lowercase().as_str() {
            "html" => ParseMode::Html,
            "markdown" | "md" => ParseMode::Markdown,
            "none" | "" => ParseMode::None,
            _ => ParseMode::Auto,
        },
        Some(_) => ParseMode::Auto,
    }
}

fn looks_like_html(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    ["<b>", "<b ", "<strong", "<i>", "<i ", "<em>", "<u>", "<s>", "<del",
     "<code", "<pre", "<a href", "<blockquote", "<tg-emoji", "<tg-spoiler",
     "<spoiler", "<emoji", "<h1", "<h2", "<h3", "<h4", "<h5", "<h6"]
        .iter().any(|tag| low.contains(tag))
}

fn looks_like_markdown(text: &str) -> bool {
    text.contains("**") || text.contains("__") || text.contains("~~")
        || text.contains('`') || text.contains("||")
        || (text.contains("](") && text.contains('['))
}

/// Build an InputMessage honoring parse_mode + link_preview.
/// Telethon defaults: link_preview=True (grammers defaults false, so
/// it must be set explicitly), parse auto-detect with HTML winning.
/// Note: grammers' HTML parser still drops <tg-emoji>/<tg-spoiler>
/// entities — that layer is the message-spec work, not telegram_api.
fn input_message_from(data: &Value, text: String)
    -> grammers_client::message::InputMessage
{
    use grammers_client::message::InputMessage;
    let mode = match parse_mode_of(data) {
        ParseMode::Auto if looks_like_html(&text) => ParseMode::Html,
        ParseMode::Auto if looks_like_markdown(&text) => ParseMode::Markdown,
        ParseMode::Auto => ParseMode::None,
        other => other,
    };
    let mut message = match mode {
        ParseMode::Html => InputMessage::new().html(&text),
        ParseMode::Markdown => InputMessage::new().markdown(&text),
        _ => InputMessage::new().text(text),
    };
    let link_preview = data.get("link_preview").and_then(|v| v.as_bool())
        .or_else(|| data.get("no_webpage").and_then(|v| v.as_bool()).map(|v| !v))
        .unwrap_or(true);
    message = message.link_preview(link_preview);
    if let Some(reply_to) = data.get("reply_to").and_then(|v| v.as_i64()) {
        message = message.reply_to(Some(reply_to as i32));
    }
    if data.get("silent").and_then(|v| v.as_bool()).unwrap_or(false) {
        message = message.silent(true);
    }
    if data.get("background").and_then(|v| v.as_bool()).unwrap_or(false) {
        message = message.background(true);
    }
    if data.get("clear_draft").and_then(|v| v.as_bool()).unwrap_or(false) {
        message = message.clear_draft(true);
    }
    if data.get("invert_media").and_then(|v| v.as_bool()).unwrap_or(false) {
        message = message.invert_media(true);
    }
    message
}

/// delete_messages with revoke + 100-id chunks (Telethon chunks
/// itself; grammers' wrapper always revokes and does not chunk).
/// Channels always delete for everyone — revoke is a no-op there.
async fn delete_messages_revoke(
    client: &grammers_client::Client,
    peer: grammers_session::types::PeerRef,
    ids: &[i32],
    revoke: bool,
) -> Result<i64, String> {
    let mut affected: i64 = 0;
    for chunk in ids.chunks(100) {
        let result = if peer.id.kind() == grammers_session::types::PeerKind::Channel {
            client.invoke(&grammers_tl_types::functions::channels::DeleteMessages {
                channel: peer.into(),
                id: chunk.to_vec(),
            }).await
        } else {
            client.invoke(&grammers_tl_types::functions::messages::DeleteMessages {
                revoke,
                id: chunk.to_vec(),
            }).await
        }.map_err(|e| e.to_string())?;
        let grammers_tl_types::enums::messages::AffectedMessages::Messages(m) = result;
        affected += i64::from(m.pts_count);
    }
    Ok(affected)
}

/// delete_dialog with revoke (grammers' wrapper hardcodes false).
async fn delete_dialog_revoke(
    client: &grammers_client::Client,
    peer: grammers_session::types::PeerRef,
    revoke: bool,
) -> Result<(), String> {
    use grammers_session::types::PeerKind;
    match peer.id.kind() {
        PeerKind::Channel => client.invoke(
            &grammers_tl_types::functions::channels::LeaveChannel {
                channel: peer.into(),
            }).await.map(drop),
        PeerKind::Chat => client.invoke(
            &grammers_tl_types::functions::messages::DeleteChatUser {
                chat_id: peer.into(),
                user_id: grammers_tl_types::enums::InputUser::UserSelf,
                revoke_history: revoke,
            }).await.map(drop),
        _ => client.invoke(
            &grammers_tl_types::functions::messages::DeleteHistory {
                just_clear: false,
                revoke,
                peer: peer.into(),
                max_id: 0,
                min_date: None,
                max_date: None,
            }).await.map(drop),
    }.map_err(|e| e.to_string())
}

async fn handle_telegram(req: &Request, state: &Arc<WebState>, rest: &str) -> Response {
    let data = if req.method == "POST" {
        match body_json(req) { Ok(v) => v, Err(r) => return r }
    } else { json!({}) };
    // Validation first (original order), client only for valid requests.
    macro_rules! client {
        () => {
            match tg_client().await {
                Ok(c) => c,
                Err(r) => return r,
            }
        };
    }
    match (req.method.as_str(), rest) {
        ("POST", "/send_message") => {
            let Some(chat) = chat_field(&data) else { return missing_field("chat") };
            let Some(text) = data.get("text").or_else(|| data.get("message"))
                .and_then(|v| v.as_str()).map(|s| s.to_string())
            else { return missing_field("text") };
            let client = client!();
            let (peer, _) = match resolve_chat(&client, &chat).await {
                Ok(v) => v,
                Err(r) => return r,
            };
            let message = input_message_from(&data, text);
            match client.send_message(peer, message).await {
                Ok(msg) => Response::success(
                    json!({"success": true, "message": serialize_tg_message(&msg)}), None),
                Err(e) => tg_error("SEND_FAILED", e),
            }
        }
        ("POST", "/edit_message") => {
            let Some(chat) = chat_field(&data) else { return missing_field("chat") };
            let Some(message_id) = data.get("message_id").or_else(|| data.get("message"))
                .and_then(|v| v.as_i64())
            else { return missing_field("message_id") };
            let Some(text) = data.get("text").and_then(|v| v.as_str()).map(|s| s.to_string())
            else { return missing_field("text") };
            let client = client!();
            let (peer, _) = match resolve_chat(&client, &chat).await {
                Ok(v) => v,
                Err(r) => return r,
            };
            let message = input_message_from(&data, text.clone());
            match client.edit_message(peer, message_id as i32, message).await {
                Ok(()) => {
                    let msg = client.get_messages_by_id(peer, &[message_id as i32]).await
                        .ok()
                        .and_then(|mut v| v.pop().flatten());
                    Response::success(json!({
                        "success": true,
                        "message": msg.as_ref().map(serialize_tg_message)
                            .unwrap_or_else(|| json!({"id": message_id, "text": text})),
                    }), None)
                }
                Err(e) => tg_error("EDIT_FAILED", e),
            }
        }
        ("POST", "/delete_messages") => {
            let Some(chat) = chat_field(&data) else { return missing_field("chat") };
            let raw_ids = data.get("message_ids").or_else(|| data.get("ids"))
                .or_else(|| data.get("message_id")).cloned().unwrap_or(Value::Null);
            let ids: Vec<i32> = match &raw_ids {
                Value::Array(items) => items.iter().filter_map(|v| v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                    .map(|v| v as i32).collect(),
                Value::Number(n) => n.as_i64().map(|v| v as i32).into_iter().collect(),
                Value::String(s) => s.parse::<i32>().into_iter().collect(),
                _ => Vec::new(),
            };
            if ids.is_empty() { return missing_field("message_ids"); }
            let client = client!();
            let (peer, _) = match resolve_chat(&client, &chat).await {
                Ok(v) => v,
                Err(r) => return r,
            };
            let revoke = data.get("revoke").and_then(|v| v.as_bool()).unwrap_or(true);
            match delete_messages_revoke(&client, peer, &ids, revoke).await {
                Ok(affected) => Response::success(json!({
                    "success": true, "deleted_ids": ids,
                    "revoke": revoke, "affected": affected,
                }), None),
                Err(e) => tg_error("DELETE_FAILED", e),
            }
        }
        ("GET", "/get_me") => {
            let client = client!();
            match client.get_me().await {
                Ok(me) => Response::success(json!({
                    "id": me.id().bare_id(),
                    "first_name": me.first_name(),
                    "last_name": me.last_name(),
                    "username": me.username(),
                    "phone": me.phone(),
                    "is_bot": me.is_bot(),
                }), None),
                Err(e) => tg_error("GET_ME_FAILED", e),
            }
        }
        ("GET", "/get_messages") | ("POST", "/get_messages") => {
            let chat = req.query_get("chat").or_else(|| req.query_get("chat_id"))
                .or_else(|| req.query_get("peer")).or_else(|| req.query_get("entity"))
                .map(|s| json!(s))
                .or_else(|| chat_field(&data));
            let Some(chat) = chat else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                                           "Missing required param 'chat'");
            };
            let limit = req.query_get("limit").and_then(|v| v.parse::<i64>().ok())
                .or_else(|| data.get("limit").and_then(|v| v.as_i64()))
                .unwrap_or(10).clamp(1, 100) as usize;
            let client = client!();
            let (peer, _) = match resolve_chat(&client, &chat).await {
                Ok(v) => v,
                Err(r) => return r,
            };
            let mut iter = client.iter_messages(peer).limit(limit);
            let mut messages = Vec::new();
            loop {
                match iter.next().await {
                    Ok(Some(msg)) => messages.push(msg),
                    Ok(None) => break,
                    Err(e) => return tg_error("GET_MESSAGES_FAILED", e),
                }
            }
            // Reply previews, like the original.
            let reply_ids: Vec<i32> = {
                let mut ids: Vec<i32> = messages.iter()
                    .filter_map(|m| m.reply_to_message_id()).collect();
                ids.sort();
                ids.dedup();
                ids
            };
            let mut parents: HashMap<i32, Value> = HashMap::new();
            if !reply_ids.is_empty() {
                if let Ok(fetched) = client.get_messages_by_id(peer, &reply_ids).await {
                    for pm in fetched.into_iter().flatten() {
                        parents.insert(pm.id(), json!({
                            "id": pm.id(),
                            "sender_id": pm.sender_id()
                                .and_then(|id| id.bot_api_dialog_id()),
                            "text": pm.text().chars().take(120).collect::<String>(),
                        }));
                    }
                }
            }
            let serialized: Vec<Value> = messages.iter().map(|msg| {
                let mut value = serialize_tg_message(msg);
                if let Some(reply_id) = msg.reply_to_message_id() {
                    if let Some(preview) = parents.get(&reply_id) {
                        if let Some(reply_to) = value.get_mut("reply_to") {
                            reply_to["preview"] = preview.clone();
                        }
                    }
                }
                value
            }).collect();
            let count = serialized.len();
            Response::success(Value::Array(serialized),
                              Some(json!({"count": count, "limit": limit})))
        }
        ("GET", "/get_unread_messages") => {
            let limit_dialogs = req.query_get("limit_dialogs")
                .and_then(|v| v.parse::<i64>().ok()).unwrap_or(20).clamp(1, 100) as usize;
            let specific = req.query_get("chat").or_else(|| req.query_get("peer"))
                .map(|s| json!(s));
            let client = client!();
            let unread_of = |dialog: &grammers_client::peer::Dialog| -> (i32, i32) {
                use grammers_tl_types::enums::Dialog as D;
                match &dialog.raw {
                    D::Dialog(d) => (d.unread_count, d.unread_mentions_count),
                    _ => (0, 0),
                }
            };
            let mut results = Vec::new();
            if let Some(chat) = specific {
                let (peer, peer_obj) = match resolve_chat(&client, &chat).await {
                    Ok(v) => v,
                    Err(r) => return r,
                };
                let mut unread_count = 0;
                let mut iter = client.iter_dialogs().limit(50);
                loop {
                    match iter.next().await {
                        Ok(Some(dialog)) => {
                            if dialog.peer_id() == peer.id {
                                unread_count = unread_of(&dialog).0;
                                break;
                            }
                        }
                        Ok(None) => break,
                        Err(e) => return tg_error("GET_UNREAD_FAILED", e),
                    }
                }
                let fetch = (unread_count.max(1) as usize).min(20);
                let mut iter = client.iter_messages(peer).limit(fetch);
                let mut messages = Vec::new();
                loop {
                    match iter.next().await {
                        Ok(Some(msg)) => messages.push(serialize_tg_message(&msg)),
                        Ok(None) => break,
                        Err(e) => return tg_error("GET_UNREAD_FAILED", e),
                    }
                }
                results.push(json!({
                    "chat_id": peer.id.bot_api_dialog_id(),
                    "title": peer_obj.as_ref().and_then(|p| p.name()).unwrap_or_default(),
                    "unread_count": unread_count,
                    "messages": messages,
                }));
            } else {
                let mut iter = client.iter_dialogs().limit(limit_dialogs);
                loop {
                    match iter.next().await {
                        Ok(Some(dialog)) => {
                            let (unread, mentions) = unread_of(&dialog);
                            if unread <= 0 {
                                continue;
                            }
                            let peer = dialog.peer_ref();
                            let fetch = (unread as usize).min(10);
                            let mut messages = Vec::new();
                            let mut msg_iter = client.iter_messages(peer).limit(fetch);
                            loop {
                                match msg_iter.next().await {
                                    Ok(Some(msg)) => messages.push(serialize_tg_message(&msg)),
                                    Ok(None) => break,
                                    Err(e) => return tg_error("GET_UNREAD_FAILED", e),
                                }
                            }
                            results.push(json!({
                                "chat_id": dialog.peer_id().bot_api_dialog_id(),
                                "title": dialog.peer().name().unwrap_or_default(),
                                "unread_count": unread,
                                "unread_mentions_count": mentions,
                                "messages": messages,
                            }));
                        }
                        Ok(None) => break,
                        Err(e) => return tg_error("GET_UNREAD_FAILED", e),
                    }
                }
            }
            let count = results.len();
            Response::success(Value::Array(results), Some(json!({"chats_count": count})))
        }
        ("POST", "/create_chat") => {
            let Some(title) = str_field(&data, &["title"]).map(|s| s.to_string()) else {
                return missing_field("title");
            };
            let users: Vec<Value> = match data.get("users") {
                Some(Value::Array(items)) => items.clone(),
                Some(Value::String(s)) => s.split(',')
                    .map(|u| u.trim()).filter(|u| !u.is_empty()).map(|u| json!(u)).collect(),
                _ => Vec::new(),
            };
            let is_channel = data.get("is_channel").and_then(|v| v.as_bool()).unwrap_or(false);
            let megagroup = data.get("megagroup").and_then(|v| v.as_bool())
                .unwrap_or(!is_channel);
            let about = data.get("about").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let client = client!();
            let result = client.invoke(&grammers_tl_types::functions::channels::CreateChannel {
                broadcast: is_channel,
                megagroup,
                for_import: false,
                forum: false,
                title: title.clone(),
                about,
                geo_point: None,
                address: None,
                ttl_period: None,
            }).await;
            let updates = match result {
                Ok(u) => u,
                Err(e) => return tg_error("CREATE_CHAT_FAILED", e),
            };
            let chats = match updates {
                grammers_tl_types::enums::Updates::Updates(u) => u.chats,
                _ => Vec::new(),
            };
            let mut chat_info = json!({"title": title});
            if let Some(chat) = chats.first() {
                let peer = grammers_client::peer::Peer::from_raw(&client, chat.clone());
                chat_info = json!({
                    "id": peer.id().bot_api_dialog_id(),
                    "title": peer.name().unwrap_or(&title),
                    "username": peer.username(),
                    "megagroup": megagroup,
                    "broadcast": is_channel,
                });
                if !users.is_empty() {
                    let mut input_users = Vec::new();
                    for user in &users {
                        match resolve_chat(&client, user).await {
                            Ok((peer_ref, _)) => input_users.push(peer_ref.into()),
                            Err(r) => return r,
                        }
                    }
                    if let Ok(Some(channel_ref)) = peer.to_ref().await {
                        if let Err(e) = client.invoke(
                            &grammers_tl_types::functions::channels::InviteToChannel {
                                channel: channel_ref.into(),
                                users: input_users,
                            },
                        ).await {
                            chat_info["invite_error"] = json!(e.to_string());
                        }
                    }
                }
            }
            Response::success(json!({"success": true, "created": true, "chat": chat_info}), None)
        }
        ("POST", "/delete_chat") => {
            let Some(chat) = chat_field(&data) else { return missing_field("chat") };
            let revoke = data.get("revoke").and_then(|v| v.as_bool()).unwrap_or(true);
            let client = client!();
            let (peer, peer_obj) = match resolve_chat(&client, &chat).await {
                Ok(v) => v,
                Err(r) => return r,
            };
            let mut deleted_completely = false;
            let is_channel = peer.id.kind()
                == grammers_session::types::PeerKind::Channel;
            let creator = matches!(
                peer_obj,
                Some(grammers_client::peer::Peer::Channel(_))
                    | Some(grammers_client::peer::Peer::Group(_))
            ) && {
                // Creator flag lives in the raw chat; resolve again cheaply
                // via get_permissions is overkill — try DeleteChannel only
                // when the dialog says we own it is not exposed, so follow
                // the original fallback: try delete, else leave dialog.
                is_channel
            };
            if creator {
                match client.invoke(&grammers_tl_types::functions::channels::DeleteChannel {
                    channel: peer.into(),
                }).await {
                    Ok(_) => deleted_completely = true,
                    Err(_) => {
                        if let Err(e) = delete_dialog_revoke(&client, peer, revoke).await {
                            return tg_error("DELETE_CHAT_FAILED", e);
                        }
                    }
                }
            } else if let Err(e) = delete_dialog_revoke(&client, peer, revoke).await {
                return tg_error("DELETE_CHAT_FAILED", e);
            }
            Response::success(json!({
                "success": true,
                "chat": chat.as_str().map(|s| s.to_string())
                    .unwrap_or_else(|| chat.to_string()),
                "deleted_completely": deleted_completely,
            }), None)
        }
        ("POST", "/run_command") => {
            let Some(command) = str_field(&data, &["command"]).map(|s| s.to_string()) else {
                return missing_field("command");
            };
            let config = read_config();
            let prefix = config.get("command_prefix").and_then(|v| v.as_str())
                .unwrap_or(".").to_string();
            let lang = config.get("language").and_then(|v| v.as_str())
                .unwrap_or("en").to_string();
            let command = command.trim().strip_prefix(&prefix)
                .unwrap_or(command.trim()).trim().to_string();
            let args = data.get("args").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let chat = data.get("chat").or_else(|| data.get("chat_id"))
                .or_else(|| data.get("peer")).cloned().unwrap_or_else(|| json!("me"));
            let client = client!();
            let (peer, _) = match resolve_chat(&client, &chat).await {
                Ok(v) => v,
                Err(r) => return r,
            };
            // System commands run in-process and edit the sent message,
            // like register.invoke; anything else is sent as an owner
            // command message for the kernel update loop to pick up.
            let (name, inline_args) = match command.split_once(char::is_whitespace) {
                Some((n, a)) if args.is_empty() => (n.to_string(), a.trim().to_string()),
                _ => (command.clone(), args.clone()),
            };
            let sent = client.send_message(
                peer,
                format!("{prefix}{command}{}", if args.is_empty() { String::new() }
                        else { format!(" {args}") }),
            ).await;
            let sent = match sent {
                Ok(m) => m,
                Err(e) => return tg_error("COMMAND_EXEC_FAILED", e),
            };
            let mut message = serialize_tg_message(&sent);
            if crate::system::SYSTEM_COMMANDS.contains(&name.as_str()) {
                if let Some(out) = crate::system::handle_system(&name, &inline_args, &prefix, &lang) {
                    let _ = client.edit_message(
                        peer,
                        sent.id(),
                        grammers_client::message::InputMessage::new().html(&out),
                    ).await;
                    message["text"] = json!(out);
                }
            }
            Response::success(json!({
                "success": true, "command": command,
                "args": data.get("args").cloned().unwrap_or(Value::Null),
                "message": message,
            }), None)
        }
        ("POST", "/exec_telegram") => {
            let Some(code) = str_field(&data, &["code"]).map(|s| s.to_string()) else {
                return missing_field("code");
            };
            if code.trim().is_empty() { return missing_field("code"); }
            let timeout = data.get("timeout").and_then(|v| v.as_f64())
                .unwrap_or(30.0).clamp(1.0, 300.0);
            exec_telegram_python(&code, timeout, state).await
        }
        ("POST", "/download_media") => {
            let Some(message_id) = data.get("message_id").and_then(|v| v.as_i64()) else {
                if data.get("message_id").is_none() {
                    return missing_field("message_id");
                }
                return Response::api_error(400, error_code::INVALID_FIELD,
                    "Field 'message_id' must be an integer");
            };
            let Some(chat) = chat_field(&data) else { return missing_field("chat") };
            let client = client!();
            let (peer, _) = match resolve_chat(&client, &chat).await {
                Ok(v) => v,
                Err(r) => return r,
            };
            let msg = match client.get_messages_by_id(peer, &[message_id as i32]).await {
                Ok(mut v) => v.pop().flatten(),
                Err(e) => return tg_error("DOWNLOAD_MEDIA_FAILED", e),
            };
            let Some(msg) = msg.filter(|m| m.media().is_some()) else {
                return Response::api_error(404, "NO_MEDIA",
                    "Message not found or has no media");
            };
            let out_dir = data.get("out_dir").and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| {
                    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
                    format!("{home}/Download/Operit/TelegramMedia")
                });
            if let Err(e) = std::fs::create_dir_all(&out_dir) {
                return tg_error("DOWNLOAD_MEDIA_FAILED", e);
            }
            let mut base = data.get("file_name").and_then(|v| v.as_str())
                .map(|s| s.to_string()).unwrap_or_else(|| message_id.to_string());
            if Path::new(&base).extension().is_none() {
                let ext = match msg.media() {
                    Some(grammers_client::media::Media::Photo(_)) => ".jpg",
                    Some(grammers_client::media::Media::Document(doc)) => {
                        match doc.mime_type() {
                            Some("image/jpeg") => ".jpg",
                            Some("image/png") => ".png",
                            Some("image/webp") => ".webp",
                            Some("image/gif") => ".gif",
                            Some("video/mp4") => ".mp4",
                            Some("audio/mpeg") => ".mp3",
                            Some("audio/ogg") => ".ogg",
                            Some("application/pdf") => ".pdf",
                            _ => ".bin",
                        }
                    }
                    _ => ".jpg",
                };
                base.push_str(ext);
            }
            let path = Path::new(&out_dir).join(&base);
            match crate::download_message_media_resilient(
                &client, &msg, &path).await {
                Ok(true) => Response::success(json!({
                    "success": true,
                    "path": path.to_string_lossy(),
                    "message_id": message_id,
                    "chat_id": msg.peer_id().bot_api_dialog_id(),
                }), None),
                Ok(false) => Response::api_error(404, "NO_MEDIA",
                    "Message not found or has no media"),
                Err(e) => tg_error("DOWNLOAD_MEDIA_FAILED", e),
            }
        }
        ("POST", "/click_button") => {
            let (Some(chat), Some(message_id)) = (
                chat_field(&data),
                data.get("message_id").and_then(|v| v.as_i64()),
            ) else {
                return Response::api_error(400, error_code::MISSING_FIELD,
                    "Missing required fields 'chat' and 'message_id'");
            };
            let button_index = data.get("button_index").and_then(|v| v.as_i64()).unwrap_or(0);
            let client = client!();
            let (peer, _) = match resolve_chat(&client, &chat).await {
                Ok(v) => v,
                Err(r) => return r,
            };
            let msg = match client.get_messages_by_id(peer, &[message_id as i32]).await {
                Ok(mut v) => v.pop().flatten(),
                Err(e) => return tg_error("CLICK_BUTTON_FAILED", e),
            };
            let Some(msg) = msg else {
                return Response::api_error(404, "MESSAGE_NOT_FOUND", "Message not found");
            };
            use grammers_tl_types::enums as tl;
            let mut flat: Vec<(String, Option<Vec<u8>>, Option<String>)> = Vec::new();
            if let Some(tl::ReplyMarkup::ReplyInlineMarkup(markup)) = msg.reply_markup() {
                for row in &markup.rows {
                    let tl::KeyboardInlineButtonRow::Row(row) = row;
                    for button in &row.buttons {
                        let tl::KeyboardInlineButton::Button(button) = button;
                        let (data_bytes, url) = match &button.r#type {
                            tl::InlineButtonType::Callback(cb) => (Some(cb.data.clone()), None),
                            tl::InlineButtonType::Url(u) => (None, Some(u.url.clone())),
                            _ => (None, None),
                        };
                        flat.push((button.text.clone(), data_bytes, url));
                    }
                }
            }
            if flat.is_empty() {
                return Response::api_error(404, "NO_BUTTONS", "Message has no buttons");
            }
            if button_index < 0 || button_index as usize >= flat.len() {
                return Response::api_error(400, "BUTTON_NOT_FOUND",
                    &format!("button_index out of range: 0..{}", flat.len() - 1));
            }
            let (text, data_bytes, url) = flat[button_index as usize].clone();
            if let Some(data_bytes) = data_bytes {
                if let Err(e) = client.invoke(
                    &grammers_tl_types::functions::messages::GetBotCallbackAnswer {
                        game: false,
                        peer: peer.into(),
                        msg_id: message_id as i32,
                        data: Some(data_bytes),
                        password: None,
                    },
                ).await {
                    return tg_error("CLICK_BUTTON_FAILED", e);
                }
            }
            Response::success(json!({
                "success": true,
                "clicked": {"index": button_index, "text": text, "url": url},
            }), None)
        }
        _ => {
            let known = TELEGRAM_ROUTES.iter().any(|(_, p)| *p == rest);
            if known { method_not_allowed("GET, POST") }
            else { Response::api_error(404, error_code::NOT_FOUND,
                &format!("Unknown telegram_api route: {} {rest}", req.method)) }
        }
    }
}

/// exec_telegram: run the snippet in python3 (original semantics: async
/// function, last expression is the return value, stdout captured). The
/// `client`/`c` shim calls back into this panel's telegram_api, so
/// send_message/get_me/delete_messages etc. act on the real account.
async fn exec_telegram_python(code: &str, timeout: f64, state: &Arc<WebState>) -> Response {
    let prefix = ext_prefix(&read_config());
    let runner = r#"
import ast, asyncio, io, json, os, pprint, sys, traceback, urllib.request
BASE = os.environ["RCUB_WEB_BASE"]
TOKEN = os.environ.get("RCUB_WEB_TOKEN", "")
def _call(method, path, payload=None):
    req = urllib.request.Request(BASE + path, method=method,
        data=json.dumps(payload).encode() if payload is not None else None,
        headers={"Content-Type": "application/json",
                 **({"Authorization": "Bearer " + TOKEN} if TOKEN else {})})
    with urllib.request.urlopen(req, timeout=30) as resp:
        return json.loads(resp.read()).get("data")
class _Client:
    async def send_message(self, chat, text, **kw):
        return _call("POST", "/send_message", {"chat": chat, "text": text, **kw})
    async def edit_message(self, chat, message_id, text, **kw):
        return _call("POST", "/edit_message", {"chat": chat, "message_id": message_id, "text": text, **kw})
    async def delete_messages(self, chat, ids, **kw):
        return _call("POST", "/delete_messages", {"chat": chat, "message_ids": ids, **kw})
    async def get_me(self):
        return _call("GET", "/get_me")
    async def get_messages(self, chat, limit=10):
        return _call("POST", "/get_messages", {"chat": chat, "limit": limit})
    async def run_command(self, command, **kw):
        return _call("POST", "/run_command", {"command": command, **kw})
client = c = _Client()
code = sys.stdin.read()
try:
    tree = ast.parse(code or "pass", mode="exec")
except SyntaxError as e:
    sys.stdout.write("\n__RCUB_EXEC__" + json.dumps(
        {"stdout": "", "return": None, "syntax_error": str(e)}))
    sys.exit(0)
_NO_RETURN = object()
if tree.body and isinstance(tree.body[-1], ast.Expr):
    tree.body[-1] = ast.copy_location(ast.Return(value=tree.body[-1].value), tree.body[-1])
tree.body.append(ast.Return(value=ast.Name(id="_NO_RETURN", ctx=ast.Load())))
fn = ast.AsyncFunctionDef(name="__exec", args=ast.arguments(
    posonlyargs=[], args=[], vararg=None, kwonlyargs=[], kw_defaults=[],
    kwarg=None, defaults=[]), body=tree.body, decorator_list=[])
module = ast.Module(body=[fn], type_ignores=[])
ast.fix_missing_locations(module)
local_vars = {"client": client, "c": client, "asyncio": asyncio, "_NO_RETURN": _NO_RETURN}
out = io.StringIO()
result = {"stdout": "", "return": None}
try:
    exec(compile(module, "<exec_telegram>", "exec"), local_vars)
    import contextlib
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
        value = asyncio.run(local_vars["__exec"]())
    if value is not _NO_RETURN:
        width = 1 if isinstance(value, (dict, list, tuple, set)) else 88
        result["return"] = value if isinstance(value, str) else pprint.pformat(value, width=width)
except SyntaxError as e:
    result["syntax_error"] = str(e)
except Exception:
    result["error"] = traceback.format_exc()
result["stdout"] = out.getvalue().rstrip("\n")
sys.stdout.write("\n__RCUB_EXEC__" + json.dumps(result))
"#;
    let started = Instant::now();
    let mut child = match tokio::process::Command::new("python3")
        .kill_on_drop(true)
        .args(["-c", runner])
        .env("RCUB_WEB_BASE", format!("http://{}{}", state.addr, prefix))
        .env("RCUB_WEB_TOKEN", state.token.clone().unwrap_or_default())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return tg_error("EXEC_FAILED", e),
    };
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt as _;
        let _ = stdin.write_all(code.as_bytes()).await;
    }
    let output = tokio::time::timeout(
        Duration::from_secs_f64(timeout),
        child.wait_with_output(),
    ).await;
    let output = match output {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return tg_error("EXEC_FAILED", e),
        Err(_) => {
            return Response::api_error(504, "TIMEOUT",
                &format!("Execution timed out after {timeout}s"));
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let Some((_, payload)) = stdout.rsplit_once("__RCUB_EXEC__") else {
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        return Response::api_error(500, "EXEC_FAILED",
            stderr.lines().last().unwrap_or("exec failed"));
    };
    let result: Value = serde_json::from_str(payload.trim()).unwrap_or(json!({}));
    if let Some(syntax) = result.get("syntax_error").and_then(|v| v.as_str()) {
        return Response::api_error(400, "SYNTAX_ERROR", &format!("Syntax error: {syntax}"));
    }
    if let Some(error) = result.get("error").and_then(|v| v.as_str()) {
        let clean = error.replace("Traceback (most recent call last):\n", "");
        let clean = clean.trim_end();
        return Response::api_error_details(500, "EXEC_FAILED",
            clean.lines().last().unwrap_or("Unknown error"),
            json!(clean.lines().collect::<Vec<_>>()));
    }
    let mut data = json!({
        "success": true,
        "stdout": result.get("stdout").cloned().unwrap_or(json!("")),
        "elapsed_ms": (started.elapsed().as_secs_f64() * 100_000.0).round() / 100.0,
    });
    if let Some(ret) = result.get("return").filter(|v| !v.is_null()) {
        data["return"] = ret.clone();
    }
    Response::success(data, None)
}

// ---------------------------------------------------------------------------
// Static files (core/web/static + core/web/img) and the setup wizard page
// ---------------------------------------------------------------------------

fn handle_static(path: &str) -> Response {
    let rel = path.trim_start_matches("/static/").trim_start_matches('/');
    if rel.is_empty() || rel.split('/').any(|seg| seg == ".." || seg.is_empty()) {
        return Response::legacy_error(404, "Not found");
    }
    // Original files win when the source tree is present next to the binary.
    let candidates = [
        PathBuf::from("core/web/static").join(rel),
        PathBuf::from("original/core/web/static").join(rel),
        PathBuf::from("core/web").join(rel),
        PathBuf::from("original/core/web").join(rel),
    ];
    for candidate in candidates {
        if candidate.is_file() {
            if let Ok(bytes) = std::fs::read(&candidate) {
                return Response::new(200, content_type_for(rel), bytes);
            }
        }
    }
    match rel {
        "css/setup.css" | "css/style.css" => Response::new(
            200, "text/css; charset=utf-8", SETUP_CSS.as_bytes().to_vec()),
        "js/setup.js" => Response::new(
            200, "application/javascript; charset=utf-8", SETUP_JS.as_bytes().to_vec()),
        _ => Response::legacy_error(404, "Not found"),
    }
}

fn content_type_for(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "css" => "text/css; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "json" => "application/json; charset=utf-8",
        _ => "application/octet-stream",
    }
}


// ---------------------------------------------------------------------------
// Routing + HTTP/1.1 server
// ---------------------------------------------------------------------------

async fn dispatch(req: &Request, state: &Arc<WebState>) -> Response {
    let config = read_config();
    let setup_mode = state.in_setup_mode(&config);
    let auth = state.auth.read().map(|a| a.clone()).unwrap_or_default();
    let authorized = auth.check_request(req);

    if req.method == "OPTIONS" {
        return Response::new(204, "text/plain", Vec::new())
            .with_header("Allow", "GET, POST, PUT, DELETE, OPTIONS".into());
    }
    // No token configured must not mean open panel: only public /
    // setup paths answer, everything else needs a token first.
    // Setup routes are public ONLY on a genuinely unconfigured
    // first install. A configured install whose session file went
    // missing must not let an unauthenticated caller replace the
    // account/bot while keeping sudo/admin/web settings.
    let public_setup = setup_mode
        && !config_is_configured(&config)
        && !Path::new(&session_path()).exists();
    if !is_public_path(&req.path, public_setup)
        && (!auth.enabled() || !authorized)
    {
        return unauthorized();
    }
    // DNS-rebinding guard: a browser page on another origin reaches
    // 127.0.0.1 with its own Host; the panel's own Host is local.
    if let Some(host) = req.header("host") {
        let h = host.trim().to_ascii_lowercase();
        let name = h.rsplit(':').next_back().unwrap_or(&h);
        let bare = h.split(':').next().unwrap_or(&h);
        let local = matches!(bare, "localhost" | "127.0.0.1" | "[::1]")
            || bare.parse::<std::net::IpAddr>().is_ok();
        let _ = name;
        if !local {
            return unauthorized();
        }
    }

    let mut response = route(req, state, &config, setup_mode, authorized).await;

    // A valid ?token= entry link becomes a cookie for the browser wizard.
    if auth.enabled() && authorized
        && req.query_get("token").is_some()
        && req.cookie(COOKIE_NAME).is_none()
    {
        if let Some(token) = extract_token(req) {
            response.headers.push(("Set-Cookie".into(), session_cookie(&token)));
        }
    }
    response
}

async fn route(req: &Request, state: &Arc<WebState>, config: &Value, setup_mode: bool, authorized: bool)
    -> Response
{
    let path = req.path.as_str();
    let method = req.method.as_str();

    // api_extender + telegram_api share the extender prefix (original).
    let prefix = ext_prefix(config);
    if let Some(rest) = strip_ext_prefix(path, &prefix) {
        if let Ok(registry) = global_registry().read() {
            if let Some(response) = registry.dispatch(req) { return response; }
            // Custom endpoints also answer under the /v1 compatibility alias.
            let mut v1_req = req.clone();
            v1_req.path = format!("{prefix}{rest}");
            if v1_req.path != req.path {
                if let Some(response) = registry.dispatch(&v1_req) { return response; }
            }
        }
        let is_telegram = TELEGRAM_ROUTES.iter().any(|(_, p)| *p == rest);
        return if is_telegram { handle_telegram(req, state, &rest).await }
               else { handle_extender(req, state, &rest) };
    }

    match (method, path) {
        ("GET", "/") | ("GET", "/bot") => Response::html(SETUP_HTML),
        ("GET", "/status") => Response::json(200, &setup_status(state, config)),
        ("GET", "/setup/reset") => {
            if setup_mode || authorized { handle_setup_reset(state) } else { unauthorized() }
        }
        ("POST", "/api/setup/send_code") => handle_setup_send_code(req, state).await,
        ("POST", "/api/setup/verify_code") => handle_setup_verify_code(req, state).await,
        ("POST", "/api/setup/qr_login") => handle_setup_qr(req, state, false).await,
        ("POST", "/api/setup/qr_poll") => handle_setup_qr(req, state, true).await,
        ("GET", "/api/setup/state") => Response::json(200, &setup_status(state, config)),
        ("POST", "/api/setup/complete") => handle_setup_complete(state).await,
        ("GET", "/api/setup/prefill") => handle_setup_prefill(),
        ("GET", "/api/bot/status") => handle_bot_status(state),
        ("POST", "/api/bot/verify_token") => handle_bot_token(req, false).await,
        ("POST", "/api/bot/save_token") => handle_bot_token(req, true).await,
        ("POST", "/api/bot/start") => handle_bot_start(state).await,
        ("POST", "/api/bot/auto_create") => handle_bot_auto_create(state).await,
        ("GET", "/api/auth/status") => Response::json(200, &json!({
            "enabled": state.auth.read().map(|a| a.enabled()).unwrap_or(false),
        })),
        ("POST", "/api/auth/login") => handle_auth_login(req, state),
        ("POST", "/api/auth/logout") => Response::json(200, &json!({"success": true}))
            .with_header("Set-Cookie",
                format!("{COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")),
        ("POST", "/api/auth/generate_token") => {
            if setup_mode || authorized { handle_auth_generate(state) } else { unauthorized() }
        }
        ("GET", "/api/status") => handle_status(state),
        (_, "/api/config") => handle_config(req, state),
        (_, "/api/modules") => handle_modules(req),
        (_, "/api/logs") => handle_logs(req, state),
        (_, "/api/plugins") => handle_plugins(req),
        ("GET", _) if path.starts_with("/static/") => handle_static(path),
        _ => {
            let known = all_routes(config).iter()
                .any(|r| r["path"].as_str() == Some(path));
            if known { method_not_allowed("GET, POST, PUT, DELETE") }
            else if path.starts_with("/api/") {
                Response::api_error(404, error_code::NOT_FOUND,
                    &format!("Unknown route: {method} {path}"))
            } else {
                Response::legacy_error(404, "Not found")
            }
        }
    }
}

/// `/api/ext/health` -> `/health`, `/api/ext/v1/health` -> `/health`.
fn strip_ext_prefix(path: &str, prefix: &str) -> Option<String> {
    let rest = path.strip_prefix(prefix)?;
    if !rest.starts_with('/') { return None; }
    let rest = rest.strip_prefix("/v1").filter(|r| r.starts_with('/')).unwrap_or(rest);
    Some(rest.to_string())
}

async fn read_request(stream: &mut TcpStream, buf: &mut Vec<u8>)
    -> io::Result<Option<Request>>
{
    loop {
        match parse_request_head(buf) {
            Ok((mut req, head_len)) => {
                let chunked = req.header("transfer-encoding")
                    .map(|v| v.to_ascii_lowercase().contains("chunked")).unwrap_or(false);
                let content_length = req.header("content-length")
                    .and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                if content_length > MAX_BODY_BYTES {
                    return Ok(Some(error_request(413)));
                }
                if req.header("expect").map(|v| v.to_ascii_lowercase().contains("100-continue"))
                    .unwrap_or(false)
                {
                    stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
                }
                if chunked {
                    match decode_chunked(&buf[head_len..]) {
                        Ok((body, used)) => {
                            req.body = body;
                            buf.drain(..head_len + used);
                            return Ok(Some(req));
                        }
                        Err(ParseError::Incomplete) => { /* read more below */ }
                        Err(ParseError::BodyTooLarge) => return Ok(Some(error_request(413))),
                        Err(_) => return Ok(Some(error_request(400))),
                    }
                } else if buf.len() >= head_len + content_length {
                    req.body = buf[head_len..head_len + content_length].to_vec();
                    buf.drain(..head_len + content_length);
                    return Ok(Some(req));
                }
            }
            Err(ParseError::Incomplete) => { /* read more below */ }
            Err(ParseError::HeadTooLarge) => return Ok(Some(error_request(431))),
            Err(_) => return Ok(Some(error_request(400))),
        }
        let mut chunk = [0u8; 8192];
        let read = tokio::time::timeout(Duration::from_secs(30), stream.read(&mut chunk)).await;
        match read {
            Ok(Ok(0)) => return Ok(None),
            Ok(Ok(n)) => buf.extend_from_slice(&chunk[..n]),
            Ok(Err(e)) => return Err(e),
            Err(_) => return Ok(None), // idle timeout
        }
        if buf.len() > MAX_HEAD_BYTES + MAX_BODY_BYTES {
            return Ok(Some(error_request(413)));
        }
    }
}

/// Marker request carrying a parse failure status in `params`.
fn error_request(status: u16) -> Request {
    let mut req = Request { method: "GET".into(), path: "/".into(), http11: true, ..Default::default() };
    req.params.insert("__parse_error".into(), status.to_string());
    req
}

async fn handle_connection(mut stream: TcpStream, state: Arc<WebState>) {
    let mut buf: Vec<u8> = Vec::with_capacity(8192);
    loop {
        let req = match read_request(&mut stream, &mut buf).await {
            Ok(Some(req)) => req,
            _ => return,
        };
        if let Some(status) = req.params.get("__parse_error")
            .and_then(|s| s.parse::<u16>().ok())
        {
            let response = Response::api_error(status,
                if status == 413 { error_code::PAYLOAD_TOO_LARGE } else { error_code::BAD_REQUEST },
                "Malformed or oversized HTTP request");
            let _ = stream.write_all(&response.serialize(false, false)).await;
            return;
        }
        let keep_alive = req.keep_alive();
        let head_only = req.method == "HEAD";
        let mut req = req;
        if head_only { req.method = "GET".into(); }
        let response = dispatch(&req, &state).await;
        if stream.write_all(&response.serialize(keep_alive, head_only)).await.is_err() {
            return;
        }
        if !keep_alive { return; }
    }
}

fn panel_auth(token: &Option<String>) -> Auth {
    match token.clone().filter(|t| !t.is_empty()) {
        Some(token) => Auth::from_token(Some(&token)),
        None => {
            let config = read_config();
            match config.get("web_panel_token").and_then(|v| v.as_str())
                .filter(|v| !v.is_empty())
            {
                Some(token) => Auth::from_token(Some(token)),
                None => {
                    let auth = Auth::from_hash(
                        config.get("web_panel_token_hash")
                            .and_then(|v| v.as_str()).map(|v| v.to_string()));
                    if auth.enabled() {
                        return auth;
                    }
                    // 0276ad5: opt-in auto-generate a panel token at
                    // startup instead of serving unauthenticated.
                    // Only the hash is saved; token printed once.
                    let auto = ["RCUB_AUTO_GENERATE_TOKEN",
                                "MCUB_AUTO_GENERATE_TOKEN"]
                        .iter()
                        .filter_map(|k| std::env::var(k).ok())
                        .any(|v| matches!(
                            v.trim().to_ascii_lowercase().as_str(),
                            "1" | "true" | "yes" | "on"));
                    if !auto {
                        return auth;
                    }
                    let token = generate_token();
                    let mut config = read_config_raw();
                    if let Some(obj) = config.as_object_mut() {
                        obj.remove("web_panel_token");
                        obj.insert("web_panel_token_hash".into(),
                                   json!(hash_token(&token)));
                    }
                    match write_config(&config) {
                        Ok(()) => {
                            println!("Web panel token: {token}");
                            Auth::from_token(Some(&token))
                        }
                        Err(e) => {
                            eprintln!(
                                "web panel token auto-generate failed: {e}");
                            auth
                        }
                    }
                }
            }
        }
    }
}

/// A running panel started in the background. The setup wizard uses
/// it to block main until login completes while the panel itself
/// keeps serving afterwards (original: wizard runner, then the
/// background panel; here one listener does both, setup routes close
/// by themselves once config+session exist).
pub struct WebPanelHandle {
    addr: String,
    state: Arc<WebState>,
    task: tokio::task::JoinHandle<io::Result<()>>,
}

impl WebPanelHandle {
    /// Actual bound address (port resolved when `:0` was passed).
    pub fn addr(&self) -> &str { &self.addr }
    pub fn setup_complete(&self) -> bool {
        self.state.setup_complete.load(std::sync::atomic::Ordering::SeqCst)
    }
    /// Wait until /api/setup/complete moved the session and signalled.
    pub async fn wait_setup_complete(&self) {
        loop {
            let notified = self.state.setup_notify.notified();
            if self.setup_complete() { return; }
            notified.await;
        }
    }
    /// Stop the panel (e.g. to restart it as the post-auth panel with
    /// a token, like the original wizard-runner cleanup).
    pub fn abort(self) { self.task.abort(); }
}

async fn serve_panel(listener: TcpListener, state: Arc<WebState>) -> io::Result<()> {
    // Accept errors are transient (EMFILE, aborted connections):
    // back off 5*min(n,10)s and keep serving instead of dying —
    // the web analogue of _run_with_reconnect.
    let mut attempt: u32 = 0;
    loop {
        match listener.accept().await {
            Ok((stream, _peer)) => {
                attempt = 0;
                let state = Arc::clone(&state);
                tokio::spawn(handle_connection(stream, state));
            }
            Err(e) => {
                attempt += 1;
                eprintln!(" [web]: accept failed ({e}), attempt {attempt}, retrying...");
                state.log("WARNING",
                    format!("Connection lost, attempt {attempt}, retrying..."));
                tokio::time::sleep(reconnect_delay(attempt)).await;
            }
        }
    }
}

async fn start_panel(addr: String, token: Option<String>, force_setup: bool)
    -> io::Result<WebPanelHandle>
{
    let auth = panel_auth(&token);
    let listener = TcpListener::bind(&addr).await?;
    let bound = listener.local_addr()
        .map(|a| a.to_string()).unwrap_or_else(|_| addr.clone());
    let state = Arc::new(WebState::new(bound.clone(), token, auth, force_setup));
    state.log("INFO", format!("Web panel started at http://{bound}"));
    println!(" [web]: {} at http://{bound} (auth {})",
             if force_setup || needs_setup() { "setup wizard" } else { "panel" },
             if state.auth.read().map(|a| a.enabled()).unwrap_or(false) { "on" } else { "off" });
    let task = tokio::spawn(serve_panel(listener, Arc::clone(&state)));
    Ok(WebPanelHandle { addr: bound, state, task })
}

/// Start the panel in the background (post-auth use).
pub async fn start_web_panel(addr: String, token: Option<String>)
    -> io::Result<WebPanelHandle>
{
    start_panel(addr, token, false).await
}

/// Start the setup wizard in the background, forcing setup mode:
/// setup routes are public even with a configured token / existing
/// config+session (forced re-auth), until /api/setup/complete.
pub async fn start_setup_wizard(addr: String, token: Option<String>)
    -> io::Result<WebPanelHandle>
{
    start_panel(addr, token, true).await
}

/// Wizard-before-auth entry point for main: start the wizard, block
/// until setup completes (config written, session moved onto
/// rcub.session), then return the still-running panel handle.
/// Main then reloads config and creates its client; it may keep the
/// handle, abort it and start the token panel, and/or inject its
/// client via set_telegram_client().
pub async fn run_setup_wizard_until_complete(addr: String, token: Option<String>)
    -> io::Result<WebPanelHandle>
{
    let panel = start_setup_wizard(addr, token).await?;
    println!("  \u{1f310}  Setup wizard  \u{2192}  http://{}/", panel.addr());
    panel.wait_setup_complete().await;
    println!("\nStarting kernel…\n");
    Ok(panel)
}

/// Start the web panel and serve until the listener fails.
///
/// `addr` is a socket address such as `"127.0.0.1:8080"` (see
/// default_web_addr()). `token` is the raw `web_panel_token`; when
/// `None`, `web_panel_token` / `web_panel_token_hash` are read from
/// config.json, and auth is disabled if neither is set (original
/// behaviour). Only the token's SHA-256 hash is kept in memory.
/// Setup routes are public while needs_setup() — so even this entry
/// point serves the wizard before auth if main starts it early and
/// unconditionally, as the original does by default.
pub async fn run_web_panel(addr: String, token: Option<String>) -> io::Result<()> {
    let panel = start_web_panel(addr, token).await?;
    match panel.task.await {
        Ok(result) => result,
        Err(e) => Err(io::Error::new(io::ErrorKind::Other, e.to_string())),
    }
}

// Setup wizard assets, embedded so the panel is a single file. Structure
// and palette follow templates/setup.html + static/css/setup.css
// (dark violet, Hubballi/JetBrains Mono, steps 1/QR/2/3/4/5); the
// original files on disk take precedence via handle_static.

const SETUP_CSS: &str = r#"
:root{--accent:#7c3aed;--accent-glow:#5b21b6;--accent-soft:rgba(124,58,237,.18);
--bg:#0d0d12;--bg2:#13131a;--card:rgba(20,18,30,.72);--border:rgba(124,58,237,.22);
--text:#e8e6f0;--text-dim:#6b6880;--input-bg:rgba(10,8,18,.7);--glow-col:#4c1d95;
--err-bg:rgba(127,29,29,.35);--err-border:rgba(239,68,68,.4);--err-text:#fca5a5}
[data-theme="light"]{--bg:#f0eefa;--bg2:#e8e2f7;--card:rgba(255,255,255,.85);
--border:rgba(124,58,237,.3);--text:#1e1a2e;--text-dim:#8b80a8;
--input-bg:rgba(255,255,255,.9);--glow-col:#c4b5fd;--err-bg:rgba(254,226,226,.8);
--err-border:rgba(239,68,68,.5);--err-text:#b91c1c}
*,*::before,*::after{box-sizing:border-box;margin:0;padding:0}
html,body{width:100%;min-height:100%;background:var(--bg);color:var(--text);
font-family:Hubballi,system-ui,sans-serif;transition:background .4s,color .4s}
.blob{position:fixed;inset:0;z-index:0;pointer-events:none;
background:radial-gradient(ellipse 60% 50% at 50% 60%,var(--glow-col) 0%,transparent 70%);opacity:.55}
.page{position:relative;z-index:2;max-width:520px;margin:0 auto;padding:32px 16px 48px}
.hidden{display:none!important}
.logo-row{text-align:center;font-size:44px;font-weight:600;letter-spacing:2px}
.logo-row .accent{color:var(--accent)}
.subtitle{text-align:center;color:var(--text-dim);margin:4px 0 24px;font-size:18px}
.top-controls{position:fixed;top:14px;right:14px;z-index:5;display:flex;gap:8px}
.icon-btn{background:var(--card);color:var(--text);border:1px solid var(--border);
border-radius:999px;padding:6px 14px;cursor:pointer;font-family:inherit}
.steps-bar{display:flex;align-items:center;gap:6px;margin-bottom:20px}
.step{display:flex;flex-direction:column;align-items:center;gap:4px;color:var(--text-dim);font-size:13px}
.step .snum{width:34px;height:34px;border-radius:50%;border:1px solid var(--border);
display:flex;align-items:center;justify-content:center;background:var(--card);font-family:'JetBrains Mono',monospace}
.step.active{color:var(--text)}
.step.active .snum{background:var(--accent);color:#fff;box-shadow:0 0 18px var(--accent-glow)}
.step.done .snum{background:var(--accent-soft);color:var(--accent)}
.sconn{flex:1;height:1px;background:var(--border);margin-bottom:18px}
.wizard-card{background:var(--card);border:1px solid var(--border);border-radius:24px;
padding:28px;backdrop-filter:blur(12px)}
.wizard-card h2{font-size:28px;margin-bottom:8px}
.hint{color:var(--text-dim);margin-bottom:18px;line-height:1.45}
.hint.small{font-size:14px}
.hint a{color:var(--accent)}
label{display:block;margin-bottom:14px}
label span{display:block;margin-bottom:6px;color:var(--text-dim)}
input{width:100%;background:var(--input-bg);color:var(--text);border:1px solid var(--border);
border-radius:14px;padding:12px 14px;font-size:16px;font-family:'JetBrains Mono',monospace;outline:none}
input:focus{border-color:var(--accent);box-shadow:0 0 0 3px var(--accent-soft)}
.btn-row{display:flex;gap:10px;margin-top:8px}
.btn-primary,.btn-ghost{flex:1;border-radius:999px;padding:13px 18px;font-size:16px;
font-family:inherit;cursor:pointer;border:1px solid var(--border);margin-top:8px;width:100%}
.btn-row .btn-primary,.btn-row .btn-ghost{margin-top:0;width:auto}
.btn-primary{background:var(--accent);color:#fff;border-color:transparent}
.btn-primary:disabled{opacity:.45;cursor:default}
.btn-ghost{background:transparent;color:var(--text)}
.qr-container{display:flex;justify-content:center;padding:18px}
.qr-image-box{width:220px;height:220px;background:#fff;border-radius:16px;
display:flex;align-items:center;justify-content:center;color:#333;font-family:'JetBrains Mono',monospace}
.done-icon{text-align:center;font-size:64px;margin-bottom:12px}
.spinner{width:38px;height:38px;margin:18px auto;border-radius:50%;
border:3px solid var(--accent-soft);border-top-color:var(--accent);animation:spin 1s linear infinite}
@keyframes spin{to{transform:rotate(360deg)}}
.reset-bar{text-align:center;color:var(--text-dim);margin-top:18px}
.reset-link{color:var(--accent);text-decoration:none}
.setup-footer{text-align:center;color:var(--text-dim);margin-top:28px;font-size:14px}
#toasts{position:fixed;top:16px;left:50%;transform:translateX(-50%);z-index:9;
display:flex;flex-direction:column;gap:8px;align-items:center}
.toast{background:var(--err-bg);border:1px solid var(--err-border);color:var(--err-text);
border-radius:14px;padding:10px 18px;max-width:90vw}
.toast.ok{background:var(--accent-soft);border-color:var(--border);color:var(--text)}
"#;

const SETUP_JS: &str = r#"
const TRANSLATIONS={en:{subtitle_setup:'First-time setup',configured_subtitle:'MCUB is already configured',
configured_title:'Welcome to MCUB!',configured_hint:'Your instance is already configured and ready to use.',
subtitle_reauth:'Session Expired',reauth_title:'Session expired',
reauth_hint:'Config exists but the Telegram session is missing. Log in again.',
subtitle_bot:'Inline Bot Settings',step_credentials:'Credentials',step_scan:'Scan',step_code:'Code',
step_bot:'Bot',step_done:'Done',s1_title:'API Credentials',
s1_hint:'Open <a href="https://my.telegram.org" target="_blank">my.telegram.org</a> → API development tools → create app → paste values below.',
label_api_id:'API ID',label_api_hash:'API Hash',label_phone:'Phone number',btn_send_code:'Send code',
btn_qr_code:'QR Code',s1qr_title:'Scan QR Code',s1qr_hint:'Scan this QR code with your Telegram app to log in.',
qr_waiting:'Waiting for scan...',btn_back:'Back',btn_check_again:'Check Again',s2_title:'Telegram Code',
s2_hint:'A code was sent to your Telegram account. Enter it below.',label_code:'Code',
btn_back_arrow:'← Back',btn_verify:'Verify →',s3_title:'Two-Factor Auth',
s3_hint:'Your account has 2FA enabled. Enter your cloud password.',label_cloud_password:'Cloud password',
btn_confirm:'Confirm →',s4_title:'Inline Bot (Optional)',
s4_hint:'Create a bot via @BotFather for inline buttons support.<br>Or skip this step and create bot later in settings.',
label_bot_token_skip:'Bot token (optional)',btn_verify_token:'Verify token',btn_auto_create:'Auto-create bot',
btn_skip:'Skip',btn_continue:'Continue →',s5_title:'Done',s5_hint:'Setup complete.',
kernel_waiting:'Waiting for kernel...',reset_configured:'Already configured?',reset_link:'Reset setup',
bot_settings_link:'Bot settings',reset_fresh:'Reset and start fresh',footer:'MCUB · RCUB web panel',
label_bot_token:'Bot token',bot_form_title:'Inline Bot',bot_form_hint:'Paste the token from @BotFather.',
btn_save_token:'Save token',bot_active_title:'Bot configured',btn_start_bot:'Start bot',loading:'Loading...'},
ru:{subtitle_setup:'Первоначальная настройка',configured_subtitle:'MCUB уже настроен',
configured_title:'Добро пожаловать в MCUB!',configured_hint:'Ваш экземпляр уже настроен и готов к работе.',
subtitle_reauth:'Сессия истекла',reauth_title:'Сессия истекла',
reauth_hint:'Конфиг есть, но сессия Telegram отсутствует. Войдите снова.',
subtitle_bot:'Настройки инлайн-бота',step_credentials:'Данные',step_scan:'Скан',step_code:'Код',
step_bot:'Бот',step_done:'Готово',s1_title:'API-данные',
s1_hint:'Откройте <a href="https://my.telegram.org" target="_blank">my.telegram.org</a> → API development tools → создайте приложение → вставьте значения ниже.',
label_api_id:'API ID',label_api_hash:'API Hash',label_phone:'Номер телефона',btn_send_code:'Отправить код',
btn_qr_code:'QR-код',s1qr_title:'Сканируйте QR-код',s1qr_hint:'Отсканируйте QR-код приложением Telegram.',
qr_waiting:'Ожидание сканирования...',btn_back:'Назад',btn_check_again:'Проверить ещё',s2_title:'Код Telegram',
s2_hint:'Код отправлен в ваш аккаунт Telegram. Введите его ниже.',label_code:'Код',
btn_back_arrow:'← Назад',btn_verify:'Подтвердить →',s3_title:'Двухфакторная аутентификация',
s3_hint:'Для аккаунта включена 2FA. Введите облачный пароль.',label_cloud_password:'Облачный пароль',
btn_confirm:'Подтвердить →',s4_title:'Инлайн-бот (необязательно)',
s4_hint:'Создайте бота через @BotFather для инлайн-кнопок.<br>Или пропустите и создайте позже в настройках.',
label_bot_token_skip:'Токен бота (необязательно)',btn_verify_token:'Проверить токен',btn_auto_create:'Создать бота автоматически',
btn_skip:'Пропустить',btn_continue:'Продолжить →',s5_title:'Готово',s5_hint:'Настройка завершена.',
kernel_waiting:'Ожидание ядра...',reset_configured:'Уже настроено?',reset_link:'Сбросить настройку',
bot_settings_link:'Настройки бота',reset_fresh:'Сбросить и начать заново',footer:'MCUB · веб-панель RCUB',
label_bot_token:'Токен бота',bot_form_title:'Инлайн-бот',bot_form_hint:'Вставьте токен от @BotFather.',
btn_save_token:'Сохранить токен',bot_active_title:'Бот настроен',btn_start_bot:'Запустить бота',loading:'Загрузка...'}};
let lang=localStorage.getItem('mcub_lang')||'en';
function t(k){return (TRANSLATIONS[lang]&&TRANSLATIONS[lang][k])||TRANSLATIONS.en[k]||k}
function applyLang(){document.querySelectorAll('[data-i18n]').forEach(e=>e.textContent=t(e.dataset.i18n));
document.querySelectorAll('[data-i18n-html]').forEach(e=>e.innerHTML=t(e.dataset.i18nHtml));
document.getElementById('langToggle').textContent=lang.toUpperCase()}
function toast(msg,ok){const d=document.createElement('div');d.className='toast'+(ok?' ok':'');
d.textContent=msg;document.getElementById('toasts').appendChild(d);setTimeout(()=>d.remove(),6000)}
async function api(path,body){const token=localStorage.getItem('mcub_token');
const r=await fetch(path,{method:body===undefined?'GET':'POST',
headers:{'Content-Type':'application/json',...(token?{Authorization:'Bearer '+token}:{})},
body:body===undefined?undefined:JSON.stringify(body)});
const data=await r.json().catch(()=>({}));
if(!r.ok)throw new Error(data.error&&data.error.message?data.error.message:(data.error||('HTTP '+r.status)));
return data}
const $=id=>document.getElementById(id);
function showStep(id){document.querySelectorAll('.wstep').forEach(e=>e.classList.add('hidden'));
$('s'+id).classList.remove('hidden');
document.querySelectorAll('.step').forEach(e=>e.classList.remove('active'));
const dot=$('dot-'+id);if(dot)dot.classList.add('active')}
function creds(){return{api_id:$('f_api_id').value.trim(),api_hash:$('f_api_hash').value.trim(),
phone:$('f_phone').value.trim()}}
async function step1(){try{await api('/api/setup/send_code',creds());showStep('2')}
catch(e){toast(e.message)}}
async function step1QR(){try{const d=await api('/api/setup/qr_login',creds());
if(d.qr_url)$('qr-image').textContent=d.qr_url;showStep('1qr')}catch(e){toast(e.message);showStep('1qr')}}
async function pollQR(){try{const d=await api('/api/setup/qr_poll',{});
if(d.requires_2fa)showStep('3');else if(d.done||d.success)showStep('4');
else $('qr-status').textContent=t('qr_waiting')}catch(e){toast(e.message)}}
async function step2(){try{const d=await api('/api/setup/verify_code',{code:$('f_code').value.trim()});
if(d.requires_2fa)showStep('3');else showStep('4')}catch(e){toast(e.message)}}
async function step3(){try{await api('/api/setup/verify_code',
{code:$('f_code').value.trim(),password:$('f_pass').value});showStep('4')}catch(e){toast(e.message)}}
async function verifyBotInSetup(){try{await api('/api/bot/verify_token',
{token:$('f_bot_token').value.trim()});$('btn4').disabled=false;toast('OK',true)}catch(e){toast(e.message)}}
async function autoCreateBot(){try{const d=await api('/api/bot/auto_create',{});
toast(d.message||'OK',true);$('btn4').disabled=false}catch(e){toast(e.message)}}
async function finishWithBot(){try{if($('f_bot_token').value.trim())
await api('/api/bot/save_token',{token:$('f_bot_token').value.trim()});
await api('/api/setup/complete',{});showStep('5');pollKernel()}catch(e){toast(e.message)}}
async function skipBot(){try{await api('/api/setup/complete',{});showStep('5');pollKernel()}
catch(e){toast(e.message)}}
async function pollKernel(){for(let i=0;i<30;i++){try{const s=await api('/api/setup/state');
if(s.done||s.has_session){$('poll-status').textContent='OK';return}}catch(e){}
await new Promise(r=>setTimeout(r,2000))}}
async function init(){applyLang();
const q=new URLSearchParams(location.search);
if(q.get('token'))localStorage.setItem('mcub_token',q.get('token'));
try{const s=await api('/api/setup/state');
if(location.pathname==='/bot'){showPage('botPage');initBot()}
else if(s.configured&&s.has_session)showPage('configuredPage');
else if(s.configured&&s.needs_reauth){showPage('reauthPage');prefill()}
else{prefill()}}catch(e){}}
function showPage(id){['setupPage','configuredPage','reauthPage','botPage']
.forEach(p=>$(p).classList.toggle('hidden',p!==id))}
async function prefill(){try{const d=await api('/api/setup/prefill');
if(d.ok&&d.api_id)$('f_api_id').value=d.api_id}catch(e){}}
async function initBot(){try{const s=await api('/api/bot/status');
$('botStatus').classList.add('hidden');
if(s.configured){$('botActions').classList.remove('hidden');
$('botUsernameDisplay').textContent=s.username?('@'+s.username):''}
else $('botForm').classList.remove('hidden')}catch(e){toast(e.message)}}
document.addEventListener('click',e=>{const a=e.target.closest('[data-action]');
if(a){const fn={step1,step1QR,pollQR,step2,step3,verifyBotInSetup,autoCreateBot,finishWithBot,skipBot,
showReauthQR:()=>{showPage('setupPage');showStep('1qr')},
showReauthCode:()=>{showPage('setupPage');showStep('1')},
goHome:()=>location.href='/',
verifyBotToken:async()=>{try{await api('/api/bot/verify_token',
{token:$('f_bot_token_page').value.trim()});$('btnBotSave').disabled=false;toast('OK',true)}
catch(err){toast(err.message)}},
saveBotToken:async()=>{try{await api('/api/bot/save_token',
{token:$('f_bot_token_page').value.trim()});toast('OK',true);initBot()}catch(err){toast(err.message)}},
startBot:async()=>{try{await api('/api/bot/start',{});toast('OK',true)}catch(err){toast(err.message)}}}[a.dataset.action];
if(fn)fn()}
const s=e.target.closest('[data-show-step]');if(s)showStep(s.dataset.showStep)});
$('langToggle').onclick=()=>{lang=lang==='en'?'ru':'en';localStorage.setItem('mcub_lang',lang);applyLang()};
$('themeToggle').onclick=()=>{const h=document.documentElement;
h.dataset.theme=h.dataset.theme==='light'?'dark':'light'};
init();
"#;

const SETUP_HTML: &str = r#"<!DOCTYPE html>
<html lang="en" data-theme="dark">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>MCUB - Setup</title>
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Hubballi&family=JetBrains+Mono:wght@300;400;600&display=swap">
<link rel="stylesheet" href="/static/css/setup.css">
</head>
<body>
<div class="blob"></div>
<div class="top-controls">
  <button class="icon-btn" id="langToggle" title="Switch language">EN</button>
  <button class="icon-btn" id="themeToggle" title="Toggle theme">🌙</button>
</div>
<div id="toasts"></div>
<div class="page" id="setupPage">
  <div class="logo-row">MC<span class="accent">UB</span></div>
  <p class="subtitle" data-i18n="subtitle_setup"></p>
  <div class="steps-bar">
    <div class="step active" id="dot-1"><span class="snum">1</span><span data-i18n="step_credentials"></span></div>
    <div class="sconn"></div>
    <div class="step" id="dot-1qr"><span class="snum">QR</span><span data-i18n="step_scan"></span></div>
    <div class="sconn"></div>
    <div class="step" id="dot-2"><span class="snum">2</span><span data-i18n="step_code"></span></div>
    <div class="sconn"></div>
    <div class="step" id="dot-3"><span class="snum">3</span><span>2FA</span></div>
    <div class="sconn"></div>
    <div class="step" id="dot-4"><span class="snum">4</span><span data-i18n="step_bot"></span></div>
    <div class="sconn"></div>
    <div class="step" id="dot-5"><span class="snum">5</span><span data-i18n="step_done"></span></div>
  </div>
  <div class="wizard-card">
    <div class="wstep" id="s1">
      <h2 data-i18n="s1_title"></h2>
      <p class="hint" data-i18n-html="s1_hint"></p>
      <label><span data-i18n="label_api_id"></span>
        <input id="f_api_id" type="text" inputmode="numeric" placeholder="12345678" autocomplete="off"></label>
      <label><span data-i18n="label_api_hash"></span>
        <input id="f_api_hash" type="text" placeholder="0123456789abcdef…" autocomplete="off"></label>
      <label><span data-i18n="label_phone"></span>
        <input id="f_phone" type="tel" placeholder="+1234567890" autocomplete="tel"></label>
      <div class="btn-row">
        <button class="btn-primary" id="btn1" data-action="step1" data-i18n="btn_send_code"></button>
        <button class="btn-ghost" id="btn1_qr" data-action="step1QR" data-i18n="btn_qr_code"></button>
      </div>
    </div>
    <div class="wstep hidden" id="s1qr">
      <h2 data-i18n="s1qr_title"></h2>
      <p class="hint" data-i18n="s1qr_hint"></p>
      <div class="qr-container"><div id="qr-image" class="qr-image-box">QR</div></div>
      <p class="hint small" id="qr-status" data-i18n="qr_waiting"></p>
      <div class="btn-row">
        <button class="btn-ghost" data-show-step="1" data-i18n="btn_back"></button>
        <button class="btn-primary" data-action="pollQR" data-i18n="btn_check_again"></button>
      </div>
    </div>
    <div class="wstep hidden" id="s2">
      <h2 data-i18n="s2_title"></h2>
      <p class="hint" data-i18n="s2_hint"></p>
      <label><span data-i18n="label_code"></span>
        <input id="f_code" type="text" inputmode="numeric" placeholder="12345" autocomplete="one-time-code" maxlength="10"></label>
      <div class="btn-row">
        <button class="btn-ghost" data-show-step="1" data-i18n="btn_back_arrow"></button>
        <button class="btn-primary" data-action="step2" data-i18n="btn_verify"></button>
      </div>
    </div>
    <div class="wstep hidden" id="s3">
      <h2 data-i18n="s3_title"></h2>
      <p class="hint" data-i18n="s3_hint"></p>
      <label><span data-i18n="label_cloud_password"></span>
        <input id="f_pass" type="password" placeholder="••••••••" autocomplete="current-password"></label>
      <div class="btn-row">
        <button class="btn-ghost" data-show-step="2" data-i18n="btn_back_arrow"></button>
        <button class="btn-primary" data-action="step3" data-i18n="btn_confirm"></button>
      </div>
    </div>
    <div class="wstep hidden" id="s4">
      <h2 data-i18n="s4_title"></h2>
      <p class="hint" data-i18n-html="s4_hint"></p>
      <label><span data-i18n="label_bot_token_skip"></span>
        <input id="f_bot_token" type="text" placeholder="1234567890:ABCdefGHIjklMNOpqrsTUVwxyz"></label>
      <button class="btn-primary" data-action="verifyBotInSetup" data-i18n="btn_verify_token"></button>
      <button class="btn-ghost" data-action="autoCreateBot" data-i18n="btn_auto_create"></button>
      <div class="btn-row">
        <button class="btn-ghost" data-action="skipBot" data-i18n="btn_skip"></button>
        <button class="btn-primary" id="btn4" data-action="finishWithBot" disabled data-i18n="btn_continue"></button>
      </div>
    </div>
    <div class="wstep hidden" id="s5">
      <div class="done-icon">✓</div>
      <h2 data-i18n="s5_title"></h2>
      <p class="hint" data-i18n="s5_hint"></p>
      <div class="spinner"></div>
      <p class="hint small" id="poll-status" data-i18n="kernel_waiting"></p>
    </div>
  </div>
  <div class="reset-bar"><span data-i18n="reset_configured"></span>
    <a href="/setup/reset" class="reset-link" data-i18n="reset_link"></a></div>
  <div class="reset-bar"><a href="/bot" class="reset-link" data-i18n="bot_settings_link"></a></div>
  <footer class="setup-footer" data-i18n="footer"></footer>
</div>
<div class="page hidden" id="configuredPage">
  <div class="logo-row">MC<span class="accent">UB</span></div>
  <p class="subtitle" data-i18n="configured_subtitle"></p>
  <div class="wizard-card">
    <div class="done-icon">✓</div>
    <h2 data-i18n="configured_title"></h2>
    <p class="hint" data-i18n="configured_hint"></p>
  </div>
  <div class="reset-bar"><a href="/setup/reset" class="reset-link" data-i18n="reset_fresh"></a></div>
  <footer class="setup-footer" data-i18n="footer"></footer>
</div>
<div class="page hidden" id="reauthPage">
  <div class="logo-row">MC<span class="accent">UB</span></div>
  <p class="subtitle" data-i18n="subtitle_reauth"></p>
  <div class="wizard-card">
    <h2 data-i18n="reauth_title"></h2>
    <p class="hint" data-i18n="reauth_hint"></p>
    <div class="btn-row">
      <button class="btn-primary" data-action="showReauthQR" data-i18n="btn_qr_code"></button>
      <button class="btn-ghost" data-action="showReauthCode" data-i18n="btn_send_code"></button>
    </div>
  </div>
  <div class="reset-bar"><a href="/setup/reset" class="reset-link" data-i18n="reset_fresh"></a></div>
  <footer class="setup-footer" data-i18n="footer"></footer>
</div>
<div class="page hidden" id="botPage">
  <div class="logo-row">MC<span class="accent">UB</span></div>
  <p class="subtitle" data-i18n="subtitle_bot"></p>
  <div class="wizard-card">
    <div id="botStatus"><div class="spinner"></div><p class="hint" data-i18n="loading"></p></div>
    <div id="botForm" class="hidden">
      <h2 data-i18n="bot_form_title"></h2>
      <p class="hint" data-i18n="bot_form_hint"></p>
      <label><span data-i18n="label_bot_token"></span>
        <input id="f_bot_token_page" type="text" placeholder="1234567890:ABCdefGHIjklMNOpqrsTUVwxyz"></label>
      <button class="btn-primary" data-action="verifyBotToken" data-i18n="btn_verify_token"></button>
      <div class="btn-row">
        <button class="btn-ghost" data-action="goHome" data-i18n="btn_back_arrow"></button>
        <button class="btn-primary" id="btnBotSave" data-action="saveBotToken" disabled data-i18n="btn_save_token"></button>
      </div>
    </div>
    <div id="botActions" class="hidden">
      <h2 data-i18n="bot_active_title"></h2>
      <p class="hint" id="botUsernameDisplay"></p>
      <div class="btn-row">
        <button class="btn-ghost" data-action="goHome" data-i18n="btn_back_arrow"></button>
        <button class="btn-primary" data-action="startBot" data-i18n="btn_start_bot"></button>
      </div>
    </div>
  </div>
</div>
<script src="/static/js/setup.js"></script>
</body>
</html>
"#;

// ---------------------------------------------------------------------------
// Unit tests: HTTP parsing, auth, registry, serialization
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn req(raw: &str) -> Request {
        parse_request_head(raw.as_bytes()).expect("parse").0
    }

    #[test]
    fn parses_request_line_query_and_headers() {
        let (r, head_len) = parse_request_head(
            b"GET /api/logs?limit=5&q=a+b%20c HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer tok\r\n\r\nBODY",
        ).unwrap();
        assert_eq!(r.method, "GET");
        assert_eq!(r.path, "/api/logs");
        assert_eq!(r.query_get("limit"), Some("5"));
        assert_eq!(r.query_get("q"), Some("a b c"));
        assert_eq!(r.header("authorization"), Some("Bearer tok"));
        assert!(r.http11 && r.keep_alive());
        assert_eq!(&b"GET /api/logs?limit=5&q=a+b%20c HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer tok\r\n\r\n"[..].len(), &head_len);
    }

    #[test]
    fn parse_incomplete_and_bad() {
        assert_eq!(parse_request_head(b"GET / HTTP/1.1\r\nHost: x").unwrap_err(),
                   ParseError::Incomplete);
        assert!(matches!(parse_request_head(b"GET http://evil/ HTTP/1.1\r\n\r\n"),
                         Err(ParseError::BadRequest(_))));
        assert!(matches!(parse_request_head(b"GET / HTTP/1.1\r\nno-colon\r\n\r\n"),
                         Err(ParseError::BadRequest(_))));
        let r = req("GET / HTTP/1.0\r\n\r\n");
        assert!(!r.keep_alive());
        let r = req("GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
        assert!(!r.keep_alive());
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("/api/ext/aliases/%D1%82%D0%B5%D1%81%D1%82", false), "/api/ext/aliases/тест");
        assert_eq!(percent_decode("a+b", true), "a b");
        assert_eq!(percent_decode("a+b", false), "a+b");
        assert_eq!(percent_decode("%zz%", false), "%zz%");
        assert_eq!(parse_query("a=1&b&c="),
                   vec![("a".into(), "1".into()), ("b".into(), "".into()), ("c".into(), "".into())]);
    }

    #[test]
    fn chunked_body() {
        let (body, used) = decode_chunked(b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\nREST").unwrap();
        assert_eq!(body, b"Wikipedia");
        assert_eq!(used, 24);
        assert_eq!(decode_chunked(b"4\r\nWi").unwrap_err(), ParseError::Incomplete);
        let (body, _) = decode_chunked(b"3;ext=1\r\nabc\r\n0\r\nX-T: 1\r\n\r\n").unwrap();
        assert_eq!(body, b"abc");
    }

    #[test]
    fn sha256_matches_hashlib_vectors() {
        // hashlib.sha256(b"").hexdigest() / (b"abc") / (b"token")
        assert_eq!(hash_token(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hash_token("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hash_token("token"),
            "3c469e9d6c5875d37a43f353d4f88e61fcf812c66eee3457465a40b0da4153e0");
        let long = "a".repeat(1000);
        assert_eq!(hash_token(&long).len(), 64);
        assert_ne!(hash_token(&long), hash_token(&format!("{long}a")));
    }

    #[test]
    fn auth_bearer_cookie_query() {
        let auth = Auth::from_token(Some("s3cret"));
        assert!(auth.enabled());
        assert!(auth.check_request(&req("GET /api/status HTTP/1.1\r\nAuthorization: Bearer s3cret\r\n\r\n")));
        assert!(!auth.check_request(&req("GET /api/status HTTP/1.1\r\nAuthorization: Bearer wrong\r\n\r\n")));
        assert!(auth.check_request(&req("GET /api/status HTTP/1.1\r\nCookie: theme=dark; mcub_token=s3cret\r\n\r\n")));
        assert!(auth.check_request(&req("GET /api/status?token=s3cret HTTP/1.1\r\n\r\n")));
        assert!(auth.check_request(&req("GET /api/status?access_token=s3cret HTTP/1.1\r\n\r\n")));
        assert!(!auth.check_request(&req("GET /api/status HTTP/1.1\r\n\r\n")));
        // Hash-only config (web_panel_token_hash) authenticates the raw token.
        let by_hash = Auth::from_hash(Some(hash_token("s3cret")));
        assert!(by_hash.check_token("s3cret"));
        assert!(!by_hash.check_token(hash_token("s3cret").as_str()));
        // No token configured: auth disabled, everything passes (original).
        assert!(Auth::default().check_request(&req("GET /api/status HTTP/1.1\r\n\r\n")));
    }

    #[test]
    #[test]
    fn security_headers_on_every_response() {
        let out = String::from_utf8(
            Response::json(200, &json!({"ok": true})).serialize(false, false))
            .unwrap();
        for header in ["X-Content-Type-Options: nosniff",
                       "X-Frame-Options: DENY",
                       "Referrer-Policy: no-referrer",
                       "Cache-Control: no-store"] {
            assert!(out.contains(header), "missing {header}: {out}");
        }
    }

    #[test]
    fn public_paths_setup_mode() {
        assert!(is_public_path("/", false));
        assert!(is_public_path("/static/css/setup.css", false));
        assert!(!is_public_path("/api/setup/send_code", false));
        assert!(is_public_path("/api/setup/send_code", true));
        assert!(!is_public_path("/api/config", true));
        assert!(!is_public_path("/api/ext/health", true));
    }

    #[test]
    fn generated_token_shape() {
        let a = generate_token();
        let b = generate_token();
        assert_eq!(a.len(), 43);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert_ne!(a, b);
        assert_eq!(redact(&a, 4).len(), 11);
    }

    #[test]
    fn registry_patterns_and_override() {
        let mut registry = EndpointRegistry::new();
        registry.register("GET", "/api/ext/echo/{name}", |r| {
            Response::success(json!({"name": r.params.get("name")}), None)
        });
        let mut r = req("GET /api/ext/echo/hello HTTP/1.1\r\n\r\n");
        let response = registry.dispatch(&r).expect("matched");
        assert_eq!(response.status, 200);
        assert!(String::from_utf8_lossy(&response.body).contains("hello"));
        r.method = "POST".into();
        assert!(registry.dispatch(&r).is_none());
        assert_eq!(match_pattern("/a/{x}/c", "/a/b/c").unwrap()["x"], "b");
        assert!(match_pattern("/a/{x}", "/a/b/c").is_none());
        assert_eq!(registry.routes().len(), 1);
    }

    #[test]
    fn ext_prefix_stripping() {
        assert_eq!(strip_ext_prefix("/api/ext/health", "/api/ext").as_deref(), Some("/health"));
        assert_eq!(strip_ext_prefix("/api/ext/v1/health", "/api/ext").as_deref(), Some("/health"));
        assert_eq!(strip_ext_prefix("/api/extra/health", "/api/ext"), None);
        assert_eq!(normalize_prefix("api/ext/"), "/api/ext");
        assert_eq!(normalize_prefix(""), "/api/ext");
    }

    #[test]
    fn serialize_message_shape() {
        let msg = serialize_message(&json!({
            "id": 7, "chat_id": -1001, "sender_id": 42, "raw_text": "hi",
            "date": "2026-12-29 15:00:00", "reply_to": {"reply_to_msg_id": 3},
            "media": {"type": "MessageMediaPhoto"},
            "file": {"name": "a.jpg", "mime_type": "image/jpeg", "size": 123},
            "buttons": [[{"text": "Yes"}, {"text": "No"}], [{"text": "Later"}]],
        }));
        let value = serde_json::to_value(&msg).unwrap();
        assert_eq!(value["id"], 7);
        assert_eq!(value["text"], "hi");
        assert_eq!(value["reply_to"]["id"], 3);
        assert_eq!(value["media"]["type"], "photo");
        assert_eq!(value["media"]["name"], "a.jpg");
        assert_eq!(value["buttons"][2]["index"], 2);
        assert_eq!(value["buttons"][0]["style"], "inline");
        // WebPage media is dropped, like the original.
        let plain = serialize_message(&json!({"media": {"type": "MessageMediaWebPage"}}));
        assert!(plain.media.is_none());
    }

    #[test]
    fn telegram_validation_and_chat_refs() {
        assert_eq!(parse_chat_ref(&json!("me")).unwrap(), ChatRef::Me);
        assert_eq!(parse_chat_ref(&json!(-100123)).unwrap(), ChatRef::Id(-100123));
        assert_eq!(
            parse_chat_ref(&json!("@Some_User")).unwrap(),
            ChatRef::Username("some_user".into())
        );
        assert_eq!(
            parse_chat_ref(&json!("https://t.me/Some_User")).unwrap(),
            ChatRef::Username("some_user".into())
        );
        assert!(parse_chat_ref(&json!("@ab")).is_err());
        assert_eq!(b64url_nopad(b"\xfb\xff"), "-_8");
        // No config/session in the test env: valid requests get the
        // original 503 CLIENT_UNAVAILABLE, invalid ones 400 first.
        std::env::set_var("RCUB_CONFIG", "/nonexistent/rcub-test-config.json");
        std::env::set_var("RCUB_SESSION", "/nonexistent/rcub-test.session");
        let state = Arc::new(WebState::new(
            "127.0.0.1:0".into(), None, Auth::default(), false));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all().build().unwrap();
        rt.block_on(async {
            let mut r = req("POST /api/ext/send_message HTTP/1.1\r\nContent-Type: application/json\r\n\r\n");
            r.body = br#"{"chat":"me"}"#.to_vec();
            let resp = handle_telegram(&r, &state, "/send_message").await;
            assert_eq!(resp.status, 400);
            assert!(String::from_utf8_lossy(&resp.body).contains("MISSING_FIELD"));
            r.body = br#"{"chat":"me","text":"hello"}"#.to_vec();
            let resp = handle_telegram(&r, &state, "/send_message").await;
            assert_eq!(resp.status, 503);
            assert!(String::from_utf8_lossy(&resp.body).contains("CLIENT_UNAVAILABLE"));
            r.body = b"not json".to_vec();
            assert_eq!(handle_telegram(&r, &state, "/send_message").await.status, 400);
            let r = req("GET /api/ext/get_me HTTP/1.1\r\n\r\n");
            assert_eq!(handle_telegram(&r, &state, "/get_me").await.status, 503);
        });
    }

    #[test]
    fn forbidden_and_secret_keys() {
        assert!(is_forbidden_config_key("api_hash"));
        assert!(is_forbidden_config_key("inline_bot_token"));
        assert!(!is_forbidden_config_key("command_prefix"));
        let redacted = redact_config(&json!({
            "api_id": 1, "api_hash": "abcdef", "command_prefix": ".", "phone": "+123",
        }));
        assert_eq!(redacted["api_hash"], "***");
        assert_eq!(redacted["phone"], "***");
        assert_eq!(redacted["command_prefix"], ".");
    }

    #[test]
    fn pagination_shape() {
        let items: Vec<Value> = (0..45).map(|i| json!(i)).collect();
        let (page, meta) = paginate(items, 3, 20);
        assert_eq!(page.len(), 5);
        assert_eq!(meta["totalPages"], 3);
        assert_eq!(meta["total"], 45);
    }

    #[test]
    fn proxy_validation_and_translation() {
        assert_eq!(proxy_url_from_config(&json!({})).unwrap(), None);
        assert_eq!(proxy_url_from_config(&json!({"proxy": null})).unwrap(), None);
        assert_eq!(
            proxy_url_from_config(&json!({"proxy": {
                "proxy_type": "socks5", "addr": "127.0.0.1", "port": 1080,
                "username": "u@x", "password": "p:ss",
            }})).unwrap().as_deref(),
            Some("socks5://u%40x:p%3Ass@127.0.0.1:1080"));
        assert_eq!(
            proxy_url_from_config(&json!({"proxy": [1, "::1", 9050, true, "user", "pw"]}))
                .unwrap().as_deref(),
            Some("socks5://user:pw@[::1]:9050"));
        // Original exact log lines for invalid proxy.
        assert_eq!(
            proxy_url_from_config(&json!({"proxy": {"proxy_type": "socks5"}})).unwrap_err(),
            "Proxy config missing required keys: {'addr', 'port'}. Expected: proxy_type, addr, port. Proxy will be ignored.");
        assert_eq!(
            proxy_url_from_config(&json!({"proxy": {
                "proxy_type": "mtproto", "addr": "h", "port": 1}})).unwrap_err(),
            "Unknown proxy_type='mtproto'. Expected one of: socks5, socks4, http. Proxy will be ignored.");
        assert_eq!(
            proxy_url_from_config(&json!({"proxy": "socks5://h:1"})).unwrap_err(),
            "Proxy config must be a dict or tuple, got str. Proxy will be ignored.");
        // socks4/http are valid in the original but grammers cannot:
        // explicit error, never silent direct.
        for kind in ["socks4", "http"] {
            let err = proxy_url_from_config(&json!({"proxy": {
                "proxy_type": kind, "addr": "h", "port": 1}})).unwrap_err();
            assert!(err.contains("not supported by grammers"), "{err}");
        }
        assert!(proxy_url_from_config(&json!({"proxy": {
            "proxy_type": 2, "addr": "h", "port": 1}})).is_err());
    }

    #[test]
    fn flood_texts_and_friendly_errors() {
        let grammers = "request error: rpc error 420: FLOOD_WAIT \
                        caused by auth.SendCode (value: 31)";
        assert_eq!(flood_wait_seconds(grammers), Some(31));
        assert_eq!(flood_wait_seconds("FLOOD_WAIT_7"), Some(7));
        assert_eq!(flood_wait_seconds("SLOWMODE_WAIT_12"), Some(12));
        assert_eq!(flood_wait_seconds("PHONE_CODE_INVALID"), None);
        let send = send_code_error(grammers);
        assert_eq!(send.status, 400);
        assert!(String::from_utf8_lossy(&send.body)
            .contains("Too many attempts. Wait 31 seconds."));
        let verify = verify_code_error(grammers);
        assert_eq!(verify.status, 429);
        assert!(String::from_utf8_lossy(&verify.body)
            .contains("Too many attempts - wait 31s"));
        assert!(String::from_utf8_lossy(
            &verify_code_error("rpc error 400: PHONE_CODE_EXPIRED").body)
            .contains("Code expired - go back and request a new one"));
        assert_eq!(friendly_error("API_ID_INVALID"), "Invalid API ID or API Hash");
        assert_eq!(friendly_error("PHONE_NUMBER_INVALID"), "Invalid phone number");
        assert!(friendly_error("connection reset")
            .starts_with("Connection failed - check your internet. "));
    }

    #[test]
    fn parse_mode_and_config_validation() {
        assert_eq!(parse_mode_of(&json!({})), ParseMode::Auto);
        assert_eq!(parse_mode_of(&json!({"parse_mode": null})), ParseMode::None);
        assert_eq!(parse_mode_of(&json!({"parse_mode": "html"})), ParseMode::Html);
        assert_eq!(parse_mode_of(&json!({"parse_mode": "md"})), ParseMode::Markdown);
        assert!(looks_like_html("<b>x</b>"));
        assert!(!looks_like_html("**x**"));
        assert!(looks_like_markdown("**x**"));
        assert_eq!(validate_config(&json!({})).len(), 3);
        assert!(validate_config(&json!({
            "api_id": "123", "api_hash": "h", "phone": "+1"})).is_empty());
        assert!(validate_config(&json!({
            "api_id": 9999999999i64, "api_hash": "h", "phone": "+1"}))
            .iter().any(|e| e.contains("api_id")));
        // Placeholder example + missing session both need the wizard.
        let placeholder = json!({"api_id": 12345678, "api_hash": "x",
                                 "phone": "+10000000000"});
        assert!(config_needs_setup(&placeholder, true));
        let real = json!({"api_id": 123, "api_hash": "h", "phone": "+1"});
        assert!(config_needs_setup(&real, false));
        assert!(!config_needs_setup(&real, true));
        assert_eq!(reconnect_delay(1), Duration::from_secs(5));
        assert_eq!(reconnect_delay(99), Duration::from_secs(50));
    }

    #[test]
    fn response_serialization() {
        let resp = Response::success(json!({"ok": true}), None);
        let raw = String::from_utf8(resp.serialize(true, false)).unwrap();
        assert!(raw.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(raw.contains("Content-Length: "));
        assert!(raw.ends_with(r#"{"data":{"ok":true}}"#));
        let head = String::from_utf8(resp.serialize(false, true)).unwrap();
        assert!(head.contains("Connection: close"));
        assert!(!head.contains(r#"{"data""#));
    }
}
