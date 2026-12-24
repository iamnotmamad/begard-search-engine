//! Full crawl-management control plane shared by the CLI, TUI and admin web
//! panel.
//!
//! All runtime switches live in the SQLite `crawl_meta` table as one JSON
//! document (`crawl_control_v1`), so a CLI/TUI command updates a live server's
//! behaviour on the very next tick instead of needing a restart. The module is
//! otherwise pure (settings, domain-policy matching, URL ingestion, audit +
//! process helpers) and unit-tested.

use crate::store::Store;
use serde::{Deserialize, Serialize};

pub const CONTROL_META: &str = "crawl_control_v1";
pub const AUDIT_LIMIT_MAX: usize = 500;
/// Default password protecting `/admin`, `/admin/crawl` and `/api/v1/admin/*`.
/// Override with `BEGARD_ADMIN_PASSWORD` (or the legacy `BEGARD_ADMIN_TOKEN`).
pub const DEFAULT_ADMIN_PASSWORD: &str = "26mio";

/// Expected admin password for this process (never empty).
pub fn admin_password() -> String {
    std::env::var("BEGARD_ADMIN_PASSWORD")
        .or_else(|_| std::env::var("BEGARD_ADMIN_TOKEN"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_ADMIN_PASSWORD.to_string())
}

fn b64_decode(input: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        let c = if chunk[2] == b'=' { 0 } else { val(chunk[2])? };
        let d = if chunk[3] == b'=' { 0 } else { val(chunk[3])? };
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            out.push((b << 4) | (c >> 2));
        }
        if chunk[3] != b'=' {
            out.push((c << 6) | d);
        }
    }
    Some(out)
}

/// Constant-time comparison of a candidate secret against the expected secret
/// (hashes both sides first so lengths never leak through timing).
pub(crate) fn secret_eq(candidate: &str, expected: &str) -> bool {
    let a = crate::accounts::sha256_hex(candidate.as_bytes());
    let b = crate::accounts::sha256_hex(expected.as_bytes());
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Whether an admin request proves knowledge of the expected password.
/// Accepted forms: `X-Admin-Token` header, `?token=` query, or HTTP Basic
/// auth (`anyuser:<password>`). An empty expected password never authorizes
/// anyone (fail closed), and comparisons are constant-time.
pub fn admin_authorized(
    expected: &str,
    header_token: Option<&str>,
    query_token: Option<&str>,
    authorization: Option<&str>,
) -> bool {
    if expected.is_empty() {
        return false;
    }
    if header_token.map(|t| secret_eq(t, expected)).unwrap_or(false)
        || query_token.map(|t| secret_eq(t, expected)).unwrap_or(false)
    {
        return true;
    }
    let Some(auth) = authorization else { return false; };
    let rest = auth
        .strip_prefix("Basic ")
        .or_else(|| auth.strip_prefix("basic "))
        .unwrap_or("");
    if rest.is_empty() {
        return false;
    }
    let Some(decoded) = b64_decode(rest.trim()) else { return false; };
    let Ok(text) = String::from_utf8(decoded) else { return false; };
    let Some((_, pass)) = text.split_once(':') else { return false; };
    secret_eq(pass, expected)
}

/// Runtime crawl-management settings persisted in `crawl_meta`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CrawlControl {
    /// Freeze the crawler: automatic ticks and user-suggestion kicks refuse to
    /// claim anything until resumed (an explicit admin force tick can override).
    pub paused: bool,
    /// Desired state of the background auto-crawl loop.
    pub auto_enabled: bool,
    /// Seconds between automatic ticks (clamped to 5..=86400).
    pub interval_secs: u64,
    /// Per-tick batch size; 0 means the full configured worker pool.
    pub batch: usize,
    /// Fixed in-flight window override; 0 lets the AIMD window adapt.
    pub window_override: usize,
    /// Frontier soft cap: stop seeding when pending >= this value; 0 disables.
    pub max_pending: usize,
    /// Max page-by-page discovery rows inserted per tick; 0 disables recursion.
    pub max_discovery_rows: usize,
    /// Whether the freshness recrawl rotation runs each tick.
    pub recrawl_enabled: bool,
    /// Whether accepted pages immediately queue their internal/external links.
    pub follow_discovery: bool,
    /// Keyless web-search discovery (ddgs library, no API keys): searches
    /// public engines for gaps, popular searches and curated topics, then
    /// queues the filtered URLs into the crawl frontier. Off by default.
    #[serde(default, alias = "google_enabled")]
    pub discovery_enabled: bool,
    /// If non-empty, only these domains (and their subdomains) may be claimed.
    pub allow_domains: Vec<String>,
    /// Domains/subdomains that must never be claimed.
    pub block_domains: Vec<String>,
    /// Admin-forced Safe Search: when true every user is locked to Safe Search
    /// on and the user preference is ignored. When false each user chooses.
    #[serde(default)]
    pub safe_search_forced: bool,
    /// Optional runtime overrides for AI feature flags (None = use the
    /// server startup config/flag). Admin settings can toggle each feature
    /// live without restarting the server.
    #[serde(default)]
    pub search_agent: Option<bool>,
    #[serde(default)]
    pub ai_sort: Option<bool>,
    #[serde(default)]
    pub web_fetch: Option<bool>,
    #[serde(default)]
    pub rescue: Option<bool>,
    #[serde(default)]
    pub sorter_agent: Option<bool>,
    #[serde(default)]
    pub finder_helper_agent: Option<bool>,
    #[serde(default)]
    pub result_agent: Option<bool>,
}

impl Default for CrawlControl {
    fn default() -> Self {
        Self {
            paused: false,
            auto_enabled: true,
            interval_secs: 10,
            batch: 0,
            window_override: 0,
            max_pending: 0,
            max_discovery_rows: 4000,
            recrawl_enabled: true,
            follow_discovery: true,
            discovery_enabled: false,
            allow_domains: Vec::new(),
            block_domains: Vec::new(),
            safe_search_forced: false,
            search_agent: None,
            ai_sort: None,
            web_fetch: None,
            rescue: None,
            sorter_agent: None,
            finder_helper_agent: None,
            result_agent: None,
        }
    }
}

/// Partial update for the admin API/CLI (`None` keeps the existing value).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CrawlControlPatch {
    pub paused: Option<bool>,
    pub auto_enabled: Option<bool>,
    pub interval_secs: Option<u64>,
    pub batch: Option<usize>,
    pub window_override: Option<usize>,
    pub max_pending: Option<usize>,
    pub max_discovery_rows: Option<usize>,
    pub recrawl_enabled: Option<bool>,
    pub follow_discovery: Option<bool>,
    #[serde(default, alias = "google_enabled")]
    pub discovery_enabled: Option<bool>,
    pub allow_domains: Option<Vec<String>>,
    pub block_domains: Option<Vec<String>>,
    pub safe_search_forced: Option<bool>,
    #[serde(default, deserialize_with = "double_option_bool")]
    pub search_agent: Option<Option<bool>>,
    #[serde(default, deserialize_with = "double_option_bool")]
    pub ai_sort: Option<Option<bool>>,
    #[serde(default, deserialize_with = "double_option_bool")]
    pub web_fetch: Option<Option<bool>>,
    #[serde(default, deserialize_with = "double_option_bool")]
    pub rescue: Option<Option<bool>>,
    #[serde(default, deserialize_with = "double_option_bool")]
    pub sorter_agent: Option<Option<bool>>,
    #[serde(default, deserialize_with = "double_option_bool")]
    pub finder_helper_agent: Option<Option<bool>>,
    #[serde(default, deserialize_with = "double_option_bool")]
    pub result_agent: Option<Option<bool>>,
}

/// Deserialize a tri-state optional flag patch: an omitted field is `None`
/// (keep the existing override), JSON `null` is `Some(None)` (clear the
/// override and fall back to the server startup/default flag), and a boolean
/// is `Some(Some(v))` (set the live override).
fn double_option_bool<'de, D>(deserializer: D) -> Result<Option<Option<bool>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct V;
    impl<'de> serde::de::Visitor<'de> for V {
        type Value = Option<Option<bool>>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a boolean, null, or absent")
        }
        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(Some(None))
        }
        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(Some(None))
        }
        fn visit_some<D>(self, d: D) -> Result<Self::Value, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            bool::deserialize(d).map(|b| Some(Some(b)))
        }
    }
    use serde::Deserialize as _;
    deserializer.deserialize_option(V)
}

/// Normalize a domain pattern: lowercase, strip scheme/path, leading `www.`
/// and wildcard prefixes (`*.` / `.`).
pub fn normalize_domain_pattern(raw: &str) -> String {
    let mut s = raw.trim().to_ascii_lowercase();
    for prefix in ["https://", "http://"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
        }
    }
    s = s.split('/').next().unwrap_or("").to_string();
    s = s.split(':').next().unwrap_or("").to_string();
    s = s.trim().trim_start_matches("*.").trim_start_matches('.').to_string();
    s = s.trim_start_matches("www.").to_string();
    s.trim_end_matches('.').to_string()
}

fn clean_domains(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = list
        .iter()
        .map(|d| normalize_domain_pattern(d))
        .filter(|d| !d.is_empty() && d.len() <= 253 && !d.contains(char::is_whitespace))
        .collect();
    out.sort();
    out.dedup();
    out
}

impl CrawlControl {
    /// Clamp numeric ranges and normalize domain lists.
    pub fn normalized(mut self) -> Self {
        self.interval_secs = self.interval_secs.clamp(5, 86_400);
        self.batch = self.batch.min(1024);
        self.window_override = self.window_override.min(4096);
        self.max_pending = self.max_pending.min(1_000_000);
        self.max_discovery_rows = self.max_discovery_rows.min(20_000);
        self.allow_domains = clean_domains(&self.allow_domains);
        self.block_domains = clean_domains(&self.block_domains);
        self
    }

    pub fn load(store: &Store) -> Self {
        store
            .meta_get(CONTROL_META)
            .and_then(|raw| serde_json::from_str::<CrawlControl>(&raw).ok())
            .unwrap_or_default()
            .normalized()
    }

    pub fn save(&self, store: &Store) -> Self {
        let clean = self.clone().normalized();
        if let Ok(raw) = serde_json::to_string(&clean) {
            store.meta_set(CONTROL_META, &raw);
        }
        clean
    }

    pub fn apply(&self, patch: &CrawlControlPatch) -> Self {
        let mut c = self.clone();
        if let Some(v) = patch.paused {
            c.paused = v;
        }
        if let Some(v) = patch.auto_enabled {
            c.auto_enabled = v;
        }
        if let Some(v) = patch.interval_secs {
            c.interval_secs = v;
        }
        if let Some(v) = patch.batch {
            c.batch = v;
        }
        if let Some(v) = patch.window_override {
            c.window_override = v;
        }
        if let Some(v) = patch.max_pending {
            c.max_pending = v;
        }
        if let Some(v) = patch.max_discovery_rows {
            c.max_discovery_rows = v;
        }
        if let Some(v) = patch.recrawl_enabled {
            c.recrawl_enabled = v;
        }
        if let Some(v) = patch.follow_discovery {
            c.follow_discovery = v;
        }
        if let Some(v) = patch.discovery_enabled {
            c.discovery_enabled = v;
        }
        if let Some(v) = &patch.allow_domains {
            c.allow_domains = v.clone();
        }
        if let Some(v) = &patch.block_domains {
            c.block_domains = v.clone();
        }
        if let Some(v) = patch.safe_search_forced {
            c.safe_search_forced = v;
        }
        if let Some(v) = patch.search_agent {
            c.search_agent = v;
        }
        if let Some(v) = patch.ai_sort {
            c.ai_sort = v;
        }
        if let Some(v) = patch.web_fetch {
            c.web_fetch = v;
        }
        if let Some(v) = patch.rescue {
            c.rescue = v;
        }
        if let Some(v) = patch.sorter_agent {
            c.sorter_agent = v;
        }
        if let Some(v) = patch.finder_helper_agent {
            c.finder_helper_agent = v;
        }
        if let Some(v) = patch.result_agent {
            c.result_agent = v;
        }
        c.normalized()
    }
}

/// Whether `domain` matches a normalized policy pattern (exact host or any
/// subdomain of it).
pub fn domain_matches(domain: &str, pattern: &str) -> bool {
    let d = normalize_domain_pattern(domain);
    let p = normalize_domain_pattern(pattern);
    if d.is_empty() || p.is_empty() {
        return false;
    }
    d == p || d.ends_with(&format!(".{p}"))
}

/// Apply the allow/block domain policy to one host.
pub fn domain_allowed(domain: &str, allow: &[String], block: &[String]) -> bool {
    if block.iter().any(|p| domain_matches(domain, p)) {
        return false;
    }
    if !allow.is_empty() && !allow.iter().any(|p| domain_matches(domain, p)) {
        return false;
    }
    true
}

/// One accepted URL from the admin/CLI add command.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ParsedUrl {
    pub url: String,
    pub domain: String,
}

/// Parse free-form admin URL input (one per line, whitespace/comma separated;
/// bare domains get `https://`). Rejects non-http(s), private/local hosts and
/// invalid URLs, returning human-readable skip reasons. Duplicates collapse.
pub fn parse_urls(text: &str) -> (Vec<ParsedUrl>, Vec<String>) {
    let mut out: Vec<ParsedUrl> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let words: Vec<String> = text
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .map(|w| w.trim().trim_matches(|c| c == '<' || c == '>' || c == '"' || c == '\'').to_string())
        .filter(|w| !w.is_empty())
        .collect();
    for raw in words {
        let candidate = if raw.starts_with("http://") || raw.starts_with("https://") {
            raw.clone()
        } else if raw.contains('.') && !raw.contains("://") {
            format!("https://{raw}")
        } else {
            skipped.push(format!("{raw}: not an http(s) URL"));
            continue;
        };
        let Ok(parsed) = reqwest::Url::parse(&candidate) else {
            skipped.push(format!("{raw}: invalid URL"));
            continue;
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            skipped.push(format!("{raw}: unsupported scheme"));
            continue;
        }
        let Some(host) = parsed.host_str() else {
            skipped.push(format!("{raw}: missing host"));
            continue;
        };
        let host_lower = host.to_ascii_lowercase();
        if crate::fetch::is_blocked_host(&host_lower) {
            skipped.push(format!("{raw}: local/private host rejected"));
            continue;
        }
        let Some(canon) = crate::crawler::canonicalize_url(parsed.as_str()) else {
            skipped.push(format!("{raw}: could not canonicalize"));
            continue;
        };
        let domain = host_lower.trim_start_matches("www.").to_string();
        if out.iter().any(|p| p.url == canon) {
            continue;
        }
        out.push(ParsedUrl { url: canon, domain });
    }
    (out, skipped)
}

/// Resident set size of this process in MiB (best effort; Linux /proc).
pub fn process_rss_mb() -> u64 {
    if let Ok(text) = std::fs::read_to_string("/proc/self/status") {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                let kb: u64 = rest
                    .split_whitespace()
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0);
                return kb / 1024;
            }
        }
    }
    0
}

/// Parse a `true/false/on/off/1/0/yes/no` CLI value.
pub fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" | "enable" | "enabled" => Some(true),
        "0" | "off" | "false" | "no" | "disable" | "disabled" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_roundtrips_and_clamps() {
        let store = Store::open_in_memory().unwrap();
        let mut c = CrawlControl::default();
        c.interval_secs = 1;
        c.batch = 99999;
        c.max_discovery_rows = 999_999;
        c.allow_domains = vec![
            "WWW.Example.ir".into(),
            "*.news.example.ir".into(),
            "https://foo.ir/path".into(),
            "".into(),
        ];
        let saved = c.save(&store);
        assert_eq!(saved.interval_secs, 5);
        assert_eq!(saved.batch, 1024);
        assert_eq!(saved.max_discovery_rows, 20_000);
        assert_eq!(saved.allow_domains, vec!["example.ir", "foo.ir", "news.example.ir"]);
        let loaded = CrawlControl::load(&store);
        assert_eq!(loaded, saved);
    }

    #[test]
    fn patch_keeps_untouched_fields() {
        let base = CrawlControl::default();
        let patched = base.apply(&CrawlControlPatch {
            paused: Some(true),
            interval_secs: Some(30),
            ..Default::default()
        });
        assert!(patched.paused);
        assert_eq!(patched.interval_secs, 30);
        assert!(patched.auto_enabled);
        assert_eq!(patched.max_discovery_rows, 4000);
        assert!(!patched.discovery_enabled);
    }

    #[test]
    fn discovery_toggle_defaults_off_and_accepts_legacy_alias() {
        let base = CrawlControl::default();
        assert!(!base.discovery_enabled);
        let legacy: CrawlControl = serde_json::from_str("{\"google_enabled\":true}").unwrap();
        assert!(legacy.discovery_enabled);
        let patched = base.apply(&CrawlControlPatch {
            discovery_enabled: Some(true),
            ..Default::default()
        });
        assert!(patched.discovery_enabled);
    }

    #[test]
    fn safe_search_and_optional_agent_flag_patch_tri_state() {
        let base = CrawlControl::default();
        assert!(!base.safe_search_forced);
        assert!(base.search_agent.is_none() && base.ai_sort.is_none());
        let p: CrawlControlPatch = serde_json::from_str(
            r#"{"safe_search_forced":true,"search_agent":true,"ai_sort":null}"#,
        )
        .unwrap();
        assert_eq!(p.safe_search_forced, Some(true));
        assert_eq!(p.search_agent, Some(Some(true)));
        // Present null clears the override; absent fields are untouched.
        assert_eq!(p.ai_sort, Some(None));
        assert_eq!(p.web_fetch, None);
        let next = base.apply(&p);
        assert!(next.safe_search_forced);
        assert_eq!(next.search_agent, Some(true));
        assert_eq!(next.ai_sort, None);
        // Saving/loading keeps the forced flag and overrides.
        let store = Store::open_in_memory().unwrap();
        next.save(&store);
        let loaded = CrawlControl::load(&store);
        assert!(loaded.safe_search_forced);
        assert_eq!(loaded.search_agent, Some(true));
        // null patch resets an existing override back to server default.
        let reset: CrawlControlPatch = serde_json::from_str(r#"{"search_agent":null}"#).unwrap();
        let after = loaded.apply(&reset);
        assert_eq!(after.search_agent, None);
        // Existing persisted controls without the new fields still load.
        let old: CrawlControl = serde_json::from_str(r#"{"interval_secs":30}"#).unwrap();
        assert!(!old.safe_search_forced);
        assert!(old.result_agent.is_none());
        assert_eq!(old.interval_secs, 30);
    }

    #[test]
    fn domain_policy_matches_subdomains_and_blocks_precedence() {
        assert!(domain_matches("news.example.ir", "example.ir"));
        assert!(domain_matches("www.example.ir", "example.ir"));
        assert!(domain_matches("example.ir", "*.example.ir"));
        assert!(!domain_matches("notexample.ir", "example.ir"));
        assert!(domain_allowed("a.example.ir", &["example.ir".into()], &[]));
        assert!(!domain_allowed("other.ir", &["example.ir".into()], &[]));
        assert!(!domain_allowed("news.example.ir", &["example.ir".into()], &["news.example.ir".into()]));
        assert!(domain_allowed("anything.ir", &[], &[]));
    }

    #[test]
    fn parse_urls_accepts_bare_domains_and_rejects_private() {
        let (ok, skip) = parse_urls(
            "example.ir/path, https://foo.ir/a\nhttp://127.0.0.1/x\nnot a url\nhttps://example.ir/path",
        );
        assert_eq!(ok.len(), 2, "ok={ok:?} skip={skip:?}");
        assert_eq!(ok[0].domain, "example.ir");
        assert!(ok[0].url.starts_with("https://example.ir/path"));
        assert_eq!(ok[1].domain, "foo.ir");
        assert!(skip.iter().any(|s| s.contains("127.0.0.1")));
        assert!(skip.iter().any(|s| s.contains("not")));
    }

    #[test]
    fn admin_auth_accepts_basic_header_query_and_rejects_wrong() {
        // "admin:26mio" -> YWRtaW46MjZtaW8=
        let basic = "Basic YWRtaW46MjZtaW8=";
        assert!(admin_authorized("26mio", None, None, Some(basic)));
        assert!(admin_authorized("26mio", Some("26mio"), None, None));
        assert!(admin_authorized("26mio", None, Some("26mio"), None));
        assert!(!admin_authorized("26mio", None, None, None));
        assert!(!admin_authorized("26mio", Some("wrong"), None, None));
        assert!(!admin_authorized("26mio", None, None, Some("Basic YWRtaW46d3Jvbmc=")));
        assert!(!admin_authorized("26mio", None, None, Some("Bearer 26mio")));
        assert!(!admin_authorized("", None, None, None));
        assert!(!admin_authorized("", Some(""), None, None));
        assert!(!admin_authorized("26mio", Some("26mio "), None, None));
        assert_eq!(DEFAULT_ADMIN_PASSWORD, "26mio");
    }

    #[test]
    fn bool_parser_handles_common_forms() {
        assert_eq!(parse_bool("ON"), Some(true));
        assert_eq!(parse_bool("0"), Some(false));
        assert_eq!(parse_bool("maybe"), None);
    }
}
