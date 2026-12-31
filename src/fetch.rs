// SSRF-safe fetching for every URL that comes from a chat command, a
// module payload, a repository listing or a config value
// (audit_full/20 #1, audit_full/15 pipeline/security).
//
// One helper for the whole binary instead of per-call-site curl flags:
//   * https only (http only where the caller explicitly allows it,
//     e.g. rich-media), no userinfo, no weird inet_aton host forms
//     (0x7f000001, 2130706433, 0177.0.0.1 are normalised, then checked);
//   * the host is resolved here and EVERY answer must be a public
//     unicast address (private/loopback/link-local/CGNAT/reserved/
//     documentation/multicast, v4-mapped and 6to4-embedded v4 too);
//   * curl is pinned to the validated addresses with --resolve, so a
//     second DNS answer (rebinding) cannot swap in a LAN address
//     between the check and the request;
//   * redirects are followed manually (max 5), each hop re-validated
//     and re-pinned, https never downgrades to http;
//   * --proto/--proto-redir, --max-filesize, --max-time, `--` before
//     the URL.
//
// Owner escape hatch for a self-hosted LAN repository:
// RCUB_ALLOW_PRIVATE_FETCH=1 disables the public-address check (the
// pinning/redirect rules stay). Default is off.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct FetchOpts {
    /// Allow plain http for the first hop (rich media). Redirects may
    /// upgrade http->https but never downgrade https->http.
    pub allow_http: bool,
    pub max_bytes: u64,
    pub timeout_secs: u64,
    pub headers: Vec<(String, String)>,
    pub user_agent: Option<String>,
    /// Repository fetches (upstream repository.py
    /// allow_redirects=False): any 3xx is an error, so a repo URL
    /// cannot bounce the fetch to a different host than the one
    /// the owner configured. Direct module/update downloads keep
    /// manual re-validated redirects.
    pub no_redirects: bool,
}

impl Default for FetchOpts {
    fn default() -> Self {
        FetchOpts {
            allow_http: false,
            max_bytes: 64 * 1024 * 1024,
            timeout_secs: 30,
            headers: Vec::new(),
            user_agent: None,
            no_redirects: false,
        }
    }
}

impl FetchOpts {
    pub fn new(max_bytes: u64, timeout_secs: u64) -> Self {
        FetchOpts { max_bytes, timeout_secs, ..Default::default() }
    }
    pub fn allow_http(mut self) -> Self {
        self.allow_http = true;
        self
    }
    pub fn no_redirects(mut self) -> Self {
        self.no_redirects = true;
        self
    }
}

fn allow_private() -> bool {
    std::env::var("RCUB_ALLOW_PRIVATE_FETCH")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// Public unicast only. Anything a LAN/metadata service could live on
/// is rejected, including the ranges std's is_private() misses
/// (CGNAT, benchmarking, documentation, 240/4, 0/8).
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(o[0] == 0                                    // 0.0.0.0/8 "this host"
        || o[0] == 10                              // private
        || (o[0] == 100 && (64..128).contains(&o[1])) // CGNAT 100.64/10
        || o[0] == 127                             // loopback
        || (o[0] == 169 && o[1] == 254)            // link-local / metadata
        || (o[0] == 172 && (16..32).contains(&o[1])) // private
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24 IETF special
        || (o[0] == 192 && o[1] == 0 && o[2] == 2) // TEST-NET-1
        || (o[0] == 192 && o[1] == 88 && o[2] == 99) // 6to4 relay (deprecated)
        || (o[0] == 192 && o[1] == 168)            // private
        // 198.18.0.0/15 benchmarking is deliberately NOT blocked:
        // fake-IP VPN/proxy DNS (Clash/sing-box, common on phones)
        // answers every public name with a 198.18.x synthetic
        // address, and curl pinned to it reaches the proxy, not a
        // LAN host. Blocking it breaks dlm/addrepo for VPN users.
        || (o[0] == 198 && o[1] == 51 && o[2] == 100) // TEST-NET-2
        || (o[0] == 203 && o[1] == 0 && o[2] == 113) // TEST-NET-3
        || o[0] >= 224) // multicast + reserved + broadcast
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let seg = ip.segments();
    // v4-mapped ::ffff:a.b.c.d and NAT64 64:ff9b::a.b.c.d embed a v4.
    if seg[..5] == [0, 0, 0, 0, 0] && seg[5] == 0xffff {
        return is_public_v4(Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            seg[6] as u8,
            (seg[7] >> 8) as u8,
            seg[7] as u8,
        ));
    }
    if seg[0] == 0x0064 && seg[1] == 0xff9b {
        return is_public_v4(Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            seg[6] as u8,
            (seg[7] >> 8) as u8,
            seg[7] as u8,
        ));
    }
    // 6to4 2002::/16 embeds the v4 in bits 16..48.
    if seg[0] == 0x2002 {
        return is_public_v4(Ipv4Addr::new(
            (seg[1] >> 8) as u8,
            seg[1] as u8,
            (seg[2] >> 8) as u8,
            seg[2] as u8,
        ));
    }
    // Global unicast is 2000::/3; everything else (loopback, ULA,
    // link-local, multicast, unspecified, site-local) is out.
    if seg[0] & 0xe000 != 0x2000 {
        return false;
    }
    if seg[0] == 0x2001 && seg[1] == 0x0db8 {
        return false; // documentation
    }
    if seg[0] == 0x2001 && seg[1] == 0x0002 {
        return false; // benchmarking
    }
    if seg[0] == 0x2001 && seg[1] == 0x0000 {
        return false; // Teredo embeds a v4 relay/client pair
    }
    true
}

/// inet_aton() host forms curl/libc accept but a dotted-quad parser
/// misses: "127.1", "2130706433", "0x7f000001", "0177.0.0.1".
/// Returns Some(addr) when the host is such a form (valid), and the
/// caller rejects hosts that look numeric but do not parse.
fn parse_inet_aton(host: &str) -> Option<Option<Ipv4Addr>> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut values: Vec<u64> = Vec::new();
    for part in &parts {
        if part.is_empty() {
            return None;
        }
        let (digits, radix) = if let Some(hex) =
            part.strip_prefix("0x").or_else(|| part.strip_prefix("0X"))
        {
            (hex, 16)
        } else if part.len() > 1 && part.starts_with('0') {
            (*part, 8)
        } else {
            (*part, 10)
        };
        if digits.is_empty()
            || !digits.chars().all(|c| c.is_digit(radix))
        {
            return None; // not a numeric host at all
        }
        match u64::from_str_radix(digits, radix) {
            Ok(v) => values.push(v),
            Err(_) => return Some(None),
        }
    }
    // Numeric-looking host: apply inet_aton range rules.
    let n = values.len();
    for (i, v) in values.iter().enumerate() {
        let limit = if i + 1 == n {
            1u64 << (8 * (5 - n)) // last part fills the remaining bytes
        } else {
            256
        };
        if *v >= limit {
            return Some(None);
        }
    }
    let mut addr: u32 = 0;
    for (i, v) in values.iter().enumerate() {
        if i + 1 == n {
            addr |= *v as u32;
        } else {
            addr |= (*v as u32) << (8 * (3 - i));
        }
    }
    Some(Some(Ipv4Addr::from(addr)))
}

#[derive(Clone, Debug)]
pub struct Validated {
    /// URL with the host normalised (aton forms become dotted quad).
    pub url: String,
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub addrs: Vec<IpAddr>,
}

impl Validated {
    /// curl arguments pinning this host:port to the validated
    /// addresses. Empty for IP literals (curl connects to the literal
    /// itself, there is no second resolution to race).
    pub fn curl_pin_args(&self) -> Vec<String> {
        if self.host.parse::<IpAddr>().is_ok() || self.addrs.is_empty() {
            return Vec::new();
        }
        let list: Vec<String> = self
            .addrs
            .iter()
            .map(|ip| match ip {
                IpAddr::V6(v6) => format!("[{v6}]"),
                IpAddr::V4(v4) => v4.to_string(),
            })
            .collect();
        vec![
            "--resolve".to_string(),
            format!("{}:{}:{}", self.host, self.port, list.join(",")),
        ]
    }
}

/// Parse + resolve + public-address check. No request is made.
pub fn validate_url(url: &str, allow_http: bool) -> Result<Validated, String> {
    let url = url.trim();
    if url.is_empty()
        || url.chars().any(|c| c.is_control() || c == ' ' || c == '\\')
    {
        return Err("invalid URL".into());
    }
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| "URL must be https://…".to_string())?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "https" && !(allow_http && scheme == "http") {
        return Err(format!("URL scheme {scheme:?} is not allowed (https only)"));
    }
    let authority_end = rest
        .find(['/', '?', '#'])
        .unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let tail = &rest[authority_end..];
    if authority.contains('@') {
        return Err("URLs with credentials are not allowed".into());
    }
    if authority.is_empty() {
        return Err("URL has no host".into());
    }
    let default_port: u16 = if scheme == "https" { 443 } else { 80 };
    let (host_raw, port) = if let Some(stripped) = authority.strip_prefix('[') {
        // IPv6 literal [::1] or [::1]:8443
        let (inside, after) = stripped
            .split_once(']')
            .ok_or_else(|| "invalid IPv6 host".to_string())?;
        let port = match after {
            "" => default_port,
            _ => after
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .filter(|p| *p != 0)
                .ok_or_else(|| "invalid port".to_string())?,
        };
        (inside.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => {
                let port = p
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p != 0)
                    .ok_or_else(|| "invalid port".to_string())?;
                (h.to_string(), port)
            }
            _ => (authority.to_string(), default_port),
        }
    };
    let host = host_raw.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.contains('%') {
        return Err("invalid host".into());
    }
    // Resolve the host to addresses, rejecting every non-public one.
    let (host, addrs): (String, Vec<IpAddr>) = if let Ok(ip) = host.parse::<IpAddr>() {
        (host.clone(), vec![ip])
    } else if let Some(aton) = parse_inet_aton(&host) {
        let ip = aton.ok_or_else(|| format!("invalid numeric host {host:?}"))?;
        (ip.to_string(), vec![IpAddr::V4(ip)])
    } else {
        if host == "localhost"
            || host.ends_with(".localhost")
            || host.ends_with(".local")
            || host.ends_with(".internal")
            || host.ends_with(".home.arpa")
        {
            return Err(format!("host {host:?} is not public"));
        }
        // Names that embed a private IPv4 (127.0.0.1.nip.io,
        // 10-0-0-1.sslip.io): under fake-IP VPN DNS the resolver
        // answer is synthetic, so the DNS check alone misses these
        // while the proxy still connects to the embedded address.
        {
            let labels: Vec<&str> = host.split('.').collect();
            let embedded_private = labels.windows(4).any(|w| {
                w.iter().all(|l| {
                    !l.is_empty()
                        && l.bytes().all(|b| b.is_ascii_digit())
                        && l.parse::<u16>().map(|n| n <= 255).unwrap_or(false)
                }) && !is_public_v4(Ipv4Addr::new(
                    w[0].parse().unwrap_or(0),
                    w[1].parse().unwrap_or(0),
                    w[2].parse().unwrap_or(0),
                    w[3].parse().unwrap_or(0),
                ))
            }) || labels.iter().any(|label| {
                let parts: Vec<&str> = label.split('-').collect();
                parts.len() == 4
                    && parts.iter().all(|l| {
                        !l.is_empty()
                            && l.bytes().all(|b| b.is_ascii_digit())
                            && l.parse::<u16>().map(|n| n <= 255).unwrap_or(false)
                    })
                    && !is_public_v4(Ipv4Addr::new(
                        parts[0].parse().unwrap_or(0),
                        parts[1].parse().unwrap_or(0),
                        parts[2].parse().unwrap_or(0),
                        parts[3].parse().unwrap_or(0),
                    ))
            });
            if embedded_private && !allow_private() {
                return Err(format!(
                    "host {host:?} embeds a non-public address; blocked (SSRF guard)"
                ));
            }
        }
        if !host.is_ascii()
            || host.starts_with(['-', '.'])
            || host.contains("..")
            || !host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        {
            return Err(format!("invalid host {host:?}"));
        }
        let resolved: Vec<IpAddr> = (host.as_str(), port)
            .to_socket_addrs()
            .map_err(|e| format!("DNS lookup for {host} failed: {e}"))?
            .map(|sa| sa.ip())
            .collect();
        let mut addrs: Vec<IpAddr> = Vec::new();
        for ip in resolved {
            if !addrs.contains(&ip) {
                addrs.push(ip);
            }
        }
        if addrs.is_empty() {
            return Err(format!("DNS lookup for {host} returned no addresses"));
        }
        (host, addrs)
    };
    if !allow_private() {
        if let Some(bad) = addrs.iter().find(|ip| !is_public_ip(**ip)) {
            return Err(format!(
                "host {host} resolves to non-public address {bad}; blocked (SSRF guard)"
            ));
        }
    }
    let authority_out = if host.contains(':') {
        if port == default_port {
            format!("[{host}]")
        } else {
            format!("[{host}]:{port}")
        }
    } else if port == default_port {
        host.clone()
    } else {
        format!("{host}:{port}")
    };
    // A fragment is never sent; drop it so it cannot confuse curl.
    let tail = tail.split('#').next().unwrap_or("");
    let tail = if tail.is_empty() { "/" } else { tail };
    Ok(Validated {
        url: format!("{scheme}://{authority_out}{tail}"),
        scheme,
        host,
        port,
        addrs,
    })
}

fn redirect_allowed(current_scheme: &str, next_scheme: &str, allow_http: bool) -> bool {
    match (current_scheme, next_scheme) {
        (_, "https") => true,
        ("http", "http") => allow_http,
        _ => false, // https -> http downgrade, or anything exotic
    }
}

/// Download `url` into `path` (overwritten per redirect hop).
/// Blocking; callers on tokio use the *_async wrappers.
pub fn fetch_to_file(url: &str, path: &Path, opts: &FetchOpts) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(opts.timeout_secs.max(1));
    let mut current = url.to_string();
    let mut current_scheme = String::new();
    for hop in 0..=5 {
        let validated = validate_url(&current, opts.allow_http)?;
        if hop > 0 && !redirect_allowed(&current_scheme, &validated.scheme, opts.allow_http) {
            return Err(format!(
                "redirect {current_scheme} -> {} is not allowed",
                validated.scheme
            ));
        }
        current_scheme = validated.scheme.clone();
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_secs()
            .max(1);
        let protos = if opts.allow_http { "=http,https" } else { "=https" };
        let mut args: Vec<String> = vec![
            "-q".into(),
            "-sS".into(),
            "--proto".into(),
            protos.into(),
            "--proto-redir".into(),
            protos.into(),
            "--max-redirs".into(),
            "0".into(),
            "--max-filesize".into(),
            opts.max_bytes.to_string(),
            "--max-time".into(),
            remaining.to_string(),
            "--connect-timeout".into(),
            remaining.min(10).to_string(),
        ];
        args.extend(validated.curl_pin_args());
        if let Some(ua) = &opts.user_agent {
            args.push("-A".into());
            args.push(ua.clone());
        }
        for (name, value) in &opts.headers {
            args.push("-H".into());
            args.push(format!("{name}: {value}"));
        }
        args.push("-o".into());
        args.push(path.to_string_lossy().to_string());
        args.push("-w".into());
        args.push("\n%{http_code} %{redirect_url}".into());
        args.push("--".into());
        args.push(validated.url.clone());
        let out = std::process::Command::new("curl")
            .args(&args)
            .output()
            .map_err(|e| format!("spawn curl: {e}"))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let status_line = stdout.lines().last().unwrap_or("").trim();
        let (code, redirect) = match status_line.split_once(' ') {
            Some((c, r)) => (c.parse::<u32>().unwrap_or(0), r.trim().to_string()),
            None => (status_line.parse::<u32>().unwrap_or(0), String::new()),
        };
        if !out.status.success() && code == 0 {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "download failed: curl exit {:?}: {}",
                out.status.code(),
                stderr.trim().chars().take(300).collect::<String>()
            ));
        }
        match code {
            200..=299 => {
                let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                if size > opts.max_bytes {
                    let _ = std::fs::remove_file(path);
                    return Err(format!(
                        "download is larger than {} bytes",
                        opts.max_bytes
                    ));
                }
                return Ok(());
            }
            301 | 302 | 303 | 307 | 308 if !redirect.is_empty() => {
                if opts.no_redirects {
                    return Err(format!(
                        "redirect from {} is not allowed for this fetch",
                        validated.host
                    ));
                }
                if hop == 5 {
                    return Err("too many redirects".into());
                }
                current = redirect;
            }
            _ => {
                // Include a short body snippet: GitHub's 403 says
                // "API rate limit exceeded" there, which is the whole
                // diagnosis; a bare code leaves the owner guessing.
                let body = std::fs::read(path)
                    .map(|b| String::from_utf8_lossy(&b).to_string())
                    .unwrap_or_default();
                let snippet: String = body
                    .chars()
                    .filter(|c| !c.is_control() || *c == ' ')
                    .take(200)
                    .collect();
                let snippet = snippet.trim();
                return Err(if snippet.is_empty() {
                    format!("download failed: HTTP {code} for {}", validated.host)
                } else {
                    format!(
                        "download failed: HTTP {code} for {}: {snippet}",
                        validated.host
                    )
                });
            }
        }
    }
    Err("too many redirects".into())
}

/// One HEAD hop: return the redirect target without following it.
/// Used by the update check to learn the latest release tag from
/// github.com/.../releases/latest when api.github.com is rate
/// limited (403 on shared VPN IPs). Same validation/pinning as a
/// download; the target is NOT trusted here, callers re-validate.
pub fn fetch_redirect(url: &str, opts: &FetchOpts) -> Result<String, String> {
    let validated = validate_url(url, opts.allow_http)?;
    let protos = if opts.allow_http { "=http,https" } else { "=https" };
    let mut args: Vec<String> = vec![
        "-q".into(),
        "-sS".into(),
        "--head".into(),
        "--proto".into(),
        protos.into(),
        "--proto-redir".into(),
        protos.into(),
        "--max-redirs".into(),
        "0".into(),
        "--max-time".into(),
        opts.timeout_secs.max(1).to_string(),
        "--connect-timeout".into(),
        opts.timeout_secs.clamp(1, 10).to_string(),
    ];
    args.extend(validated.curl_pin_args());
    if let Some(ua) = &opts.user_agent {
        args.push("-A".into());
        args.push(ua.clone());
    }
    for (name, value) in &opts.headers {
        args.push("-H".into());
        args.push(format!("{name}: {value}"));
    }
    args.push("-o".into());
    args.push("/dev/null".into());
    args.push("-w".into());
    args.push("\n%{http_code} %{redirect_url}".into());
    args.push("--".into());
    args.push(validated.url.clone());
    let out = std::process::Command::new("curl")
        .args(&args)
        .output()
        .map_err(|e| format!("spawn curl: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let status_line = stdout.lines().last().unwrap_or("").trim();
    let (code, redirect) = match status_line.split_once(' ') {
        Some((c, r)) => (c.parse::<u32>().unwrap_or(0), r.trim().to_string()),
        None => (status_line.parse::<u32>().unwrap_or(0), String::new()),
    };
    if matches!(code, 301 | 302 | 303 | 307 | 308) && !redirect.is_empty() {
        // Never hand back a downgrade or an exotic scheme.
        let next = validate_url(&redirect, opts.allow_http)?;
        if !redirect_allowed(&validated.scheme, &next.scheme, opts.allow_http) {
            return Err(format!(
                "redirect {} -> {} is not allowed",
                validated.scheme, next.scheme
            ));
        }
        return Ok(redirect);
    }
    if !out.status.success() && code == 0 {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "download failed: curl exit {:?}: {}",
            out.status.code(),
            stderr.trim().chars().take(300).collect::<String>()
        ));
    }
    Err(format!(
        "download failed: HTTP {code} for {} (no redirect)",
        validated.host
    ))
}

fn temp_path() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "rcub-fetch-{}-{nanos}-{n}",
        std::process::id()
    ))
}

pub fn fetch_bytes(url: &str, opts: &FetchOpts) -> Result<Vec<u8>, String> {
    let path = temp_path();
    let result = fetch_to_file(url, &path, opts)
        .and_then(|()| std::fs::read(&path).map_err(|e| e.to_string()));
    let _ = std::fs::remove_file(&path);
    result
}

pub async fn fetch_bytes_async(url: String, opts: FetchOpts) -> Result<Vec<u8>, String> {
    tokio::task::spawn_blocking(move || fetch_bytes(&url, &opts))
        .await
        .map_err(|e| format!("fetch task: {e}"))?
}

pub async fn fetch_to_file_async(
    url: String,
    path: PathBuf,
    opts: FetchOpts,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || fetch_to_file(&url, &path, &opts))
        .await
        .map_err(|e| format!("fetch task: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    #[test]
    fn no_redirects_opt_is_opt_in() {
        assert!(!FetchOpts::default().no_redirects);
        assert!(FetchOpts::new(1024, 5).no_redirects().no_redirects);
    }

    #[test]
    fn public_ip_table() {
        // 198.18.x = fake-IP VPN DNS answers, see is_public_v4.
        for ok in ["8.8.8.8", "93.184.215.14", "1.1.1.1", "185.199.108.153", "198.18.27.101"] {
            assert!(is_public_ip(v4(ok)), "{ok} must be public");
        }
        for bad in [
            "127.0.0.1", "10.0.0.1", "172.16.0.1", "172.31.255.255",
            "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0",
            "0.1.2.3", "192.0.0.1", "192.0.2.1",
            "198.51.100.1", "203.0.113.1", "224.0.0.1", "240.0.0.1",
            "255.255.255.255",
        ] {
            assert!(!is_public_ip(v4(bad)), "{bad} must be blocked");
        }
        for ok in ["2606:2800:21f:cb07:6820:80da:af6b:8b2c", "2001:4860:4860::8888"] {
            assert!(is_public_ip(v4(ok)), "{ok} must be public");
        }
        for bad in [
            "::1", "::", "fe80::1", "fc00::1", "fd00::1", "ff02::1",
            "2001:db8::1", "::ffff:127.0.0.1", "::ffff:10.0.0.1",
            "64:ff9b::a9fe:a9fe", "2002:7f00:1::1", "2001::1",
        ] {
            assert!(!is_public_ip(v4(bad)), "{bad} must be blocked");
        }
        assert!(is_public_ip(v4("::ffff:8.8.8.8")));
    }

    #[test]
    fn url_table_blocked() {
        for url in [
            "https://127.0.0.1/x",
            "https://127.1/x",
            "https://2130706433/x",
            "https://0x7f000001/x",
            "https://0177.0.0.1/x",
            "https://[::1]/x",
            "https://[::ffff:127.0.0.1]/x",
            "https://169.254.169.254/latest/meta-data/",
            "https://10.0.0.1/x",
            "https://192.168.0.1/x",
            "https://localhost/x",
            "https://foo.localhost/x",
            "https://127.0.0.1.nip.io/x",
            "https://10-0-0-1.sslip.io/x",
            "https://printer.local/x",
            "http://8.8.8.8/x",              // http not allowed here
            "https://user:pass@8.8.8.8/x",   // credentials
            "https://8.8.8.8@127.0.0.1/x",   // userinfo confusion
            "file:///etc/passwd",
            "https://999.1.1.1/x",
            "https://8.8.8.8:0/x",
            "https:///x",
        ] {
            assert!(validate_url(url, false).is_err(), "{url} must be blocked");
        }
    }

    #[test]
    fn url_table_allowed_literals() {
        // IP literals need no DNS, so these are hermetic.
        let v = validate_url("https://93.184.215.14/path?q=1", false).unwrap();
        assert_eq!(v.url, "https://93.184.215.14/path?q=1");
        assert!(v.curl_pin_args().is_empty());
        let v = validate_url("https://0x08080808/x", false).unwrap();
        assert_eq!(v.url, "https://8.8.8.8/x");
        let v = validate_url("http://8.8.8.8:8080/x", true).unwrap();
        assert_eq!(v.port, 8080);
        assert!(validate_url("http://8.8.8.8/x", false).is_err());
    }

    #[test]
    fn redirect_rules() {
        assert!(redirect_allowed("https", "https", false));
        assert!(redirect_allowed("http", "https", true));
        assert!(redirect_allowed("http", "http", true));
        assert!(!redirect_allowed("https", "http", true));
        assert!(!redirect_allowed("https", "http", false));
        assert!(!redirect_allowed("http", "http", false));
    }
}
