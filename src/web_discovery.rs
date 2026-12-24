//! Keyless web-search driven discovery using the `ddgs` Rust library.
//!
//! No API keys, accounts or paid quotas are involved: `ddgs` is the Rust port
//! of the Python `ddgs` (formerly `duckduckgo_search`) package and extracts
//! public web search result pages. When enabled in the crawl control plane,
//! the auto-crawler asks keyless search engines for fresh results on
//! under-served user queries, popular searches and a curated set of Persian
//! topics. Returned URLs are filtered (crawlable hosts, domain policy, no
//! assets/traps), queued as the high-priority `web-discovery` source and then
//! fetched, extracted and indexed by the regular crawl pipeline.
//!
//! The default backend chain is `auto`, which tries Yandex first (fast and
//! reliable for Persian) and falls back through Yahoo, Brave, Startpage,
//! Mojeek, Wikipedia, Grokipedia and DuckDuckGo HTML/Lite/Instant Answer. The
//! crate's Google scraping backend is deliberately never used.

use crate::config;
use crate::crawl_admin::{domain_allowed, normalize_domain_pattern};
use crate::crawl_policy;
use crate::crawler;
use crate::store::Store;
use ddgs::{Ddgs, SafeSearch, TextBackend, TextOptions, TextResult};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::time::Duration;

pub const META_LAST_ATTEMPT: &str = "discovery_last_attempt";
pub const META_LAST_RUN: &str = "discovery_last_run";
pub const META_LAST_QUERY: &str = "discovery_last_query";
pub const META_LAST_ERROR: &str = "discovery_last_error";
pub const META_CURSOR: &str = "discovery_query_cursor";
pub const META_DAY: &str = "discovery_quota_day";
pub const META_DAY_USED: &str = "discovery_quota_used";
pub const META_TOTAL_QUERIES: &str = "discovery_total_queries";
pub const META_TOTAL_RESULTS: &str = "discovery_total_results";
pub const META_TOTAL_QUEUED: &str = "discovery_total_queued";

pub const DEFAULT_INTERVAL_SECS: u64 = 600;
pub const DEFAULT_DAILY_LIMIT: usize = 90;
/// Default number of external results requested/crawled per query. The user
/// requirement is at least 20–30 results; the backend fallback chain fills
/// across engines until this many unique filtered URLs are collected.
pub const DEFAULT_RESULTS_PER_QUERY: usize = 30;
pub const MAX_RESULTS_PER_QUERY: usize = 30;
pub const DEFAULT_TIMEOUT_SECS: u64 = 45;

/// Curated Persian discovery topics used when there are no user demand
/// signals (or to broaden coverage between them).
pub const SEED_QUERIES: &[&str] = &[
    "اخبار ایران",
    "هوش مصنوعی",
    "آموزش برنامه نویسی",
    "فناوری اطلاعات",
    "استارتاپ ایرانی",
    "بورس اوراق بهادار",
    "ارز دیجیتال",
    "اقتصاد ایران",
    "سلامت و پزشکی",
    "ورزش ایران",
    "فوتبال",
    "سفر و گردشگری",
    "آشپزی ایرانی",
    "دانشگاه‌های ایران",
    "کنکور سراسری",
    "استخدام و کاریابی",
    "خودرو",
    "بازار مسکن",
    "سینما و فیلم",
    "سریال ایرانی",
    "موسیقی ایرانی",
    "معرفی کتاب",
    "بازی‌های ویدئویی",
    "موبایل و تبلت",
    "لپ‌تاپ",
    "شبکه‌های اجتماعی",
    "امنیت سایبری",
    "یادگیری ماشین",
    "طراحی سایت",
    "فروشگاه اینترنتی",
    "مد و زیبایی",
    "سلامت روان",
    "کسب‌وکار و کارآفرینی",
    "رایانش ابری",
    "واقعیت مجازی",
    "اینترنت اشیا",
    "بلاکچین",
    "رباتیک",
    "انرژی‌های تجدیدپذیر",
    "محیط زیست",
    "تاریخ ایران",
    "فرهنگ و هنر",
    "شعر فارسی",
    "آموزش زبان انگلیسی",
    "مهاجرت تحصیلی",
    "طبیعت‌گردی",
    "بدنسازی",
    "تغذیه سالم",
    "والیبال",
    "شطرنج",
    "عکاسی",
    "معماری",
    "هوش تجاری",
    "تحلیل داده",
    "پایتون",
    "جاوااسکریپت",
    "لینوکس",
    "ویندوز",
];

#[derive(Debug, Clone)]
pub struct DiscoveryConfig {
    /// Minimum seconds between background discovery queries.
    pub interval_secs: u64,
    /// Hard daily cap on queries (a self-imposed politeness budget).
    pub daily_limit: usize,
    /// Results requested per query (1..=30, default 30).
    pub results_per_query: usize,
    /// ddgs backend name: `auto` (default fallback chain) or one explicit
    /// keyless engine (`yandex`, `yahoo`, `brave`, `startpage`, `mojeek`,
    /// `wikipedia`, `grokipedia`, `html`, `lite`, `api`).
    pub backend: String,
    /// Overall budget for trying the fallback chain (seconds).
    pub timeout_secs: u64,
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            interval_secs: DEFAULT_INTERVAL_SECS,
            daily_limit: DEFAULT_DAILY_LIMIT,
            results_per_query: DEFAULT_RESULTS_PER_QUERY,
            backend: "auto".into(),
            timeout_secs: DEFAULT_TIMEOUT_SECS,
        }
    }
}

impl DiscoveryConfig {
    /// Read limits/backend from the process environment. Also calls
    /// `config::load_dotenv()` so keys newly added to `.env` are picked up
    /// without restarting the server. No API credentials are needed.
    pub fn from_env() -> Self {
        config::load_dotenv();
        let d = Self::default();
        let interval = std::env::var("DISCOVERY_INTERVAL_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(d.interval_secs)
            .clamp(60, 86_400);
        let daily_limit = std::env::var("DISCOVERY_DAILY_LIMIT")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(d.daily_limit)
            .clamp(1, 10_000);
        let results_per_query = std::env::var("DISCOVERY_RESULTS")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(d.results_per_query)
            .clamp(1, MAX_RESULTS_PER_QUERY);
        let timeout_secs = std::env::var("DISCOVERY_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(d.timeout_secs)
            .clamp(5, 120);
        let backend = std::env::var("DISCOVERY_BACKEND")
            .ok()
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty())
            .unwrap_or(d.backend);
        Self {
            interval_secs: interval,
            daily_limit,
            results_per_query,
            backend,
            timeout_secs,
        }
    }
}

/// One filtered result from a keyless web search.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiscoveryResult {
    pub url: String,
    pub domain: String,
    pub title: String,
    pub snippet: String,
    pub query: String,
}

impl DiscoveryResult {
    /// Normalized URL (https upgrade, fragment stripped, tracked params
    /// dropped) used as the frontier key.
    pub fn canonical_url(&self) -> Option<String> {
        crawler::canonicalize_url(&self.url)
    }
}

/// Resolve a configured backend name to the ordered ddgs keyless fallback
/// chain. Never returns the crate's Google scraper or `All` (which includes
/// it) — discovery stays fully keyless and Google-free.
pub fn backend_chain(name: &str) -> Result<Vec<(&'static str, TextBackend)>, String> {
    let key = name.trim().to_ascii_lowercase();
    let single = |label: &'static str, backend: TextBackend| Ok(vec![(label, backend)]);
    match key.as_str() {
        "" | "auto" | "fallback" => Ok(vec![
            ("yandex", TextBackend::Yandex),
            ("yahoo", TextBackend::Yahoo),
            ("brave", TextBackend::Brave),
            ("startpage", TextBackend::Startpage),
            ("mojeek", TextBackend::Mojeek),
            ("wikipedia", TextBackend::Wikipedia),
            ("grokipedia", TextBackend::Grokipedia),
            ("html", TextBackend::Html),
            ("lite", TextBackend::Lite),
            ("api", TextBackend::Api),
        ]),
        "yandex" => single("yandex", TextBackend::Yandex),
        "yahoo" => single("yahoo", TextBackend::Yahoo),
        "brave" => single("brave", TextBackend::Brave),
        "startpage" => single("startpage", TextBackend::Startpage),
        "mojeek" => single("mojeek", TextBackend::Mojeek),
        "wikipedia" => single("wikipedia", TextBackend::Wikipedia),
        "grokipedia" => single("grokipedia", TextBackend::Grokipedia),
        "html" | "duckduckgo" | "ddg" => single("html", TextBackend::Html),
        "lite" => single("lite", TextBackend::Lite),
        "api" => single("api", TextBackend::Api),
        "google" | "all" => Err(
            "google/all backends are disabled; use auto or a keyless engine (yandex, yahoo, brave, startpage, mojeek, wikipedia, html, lite, api)"
                .into(),
        ),
        other => Err(format!(
            "unknown discovery backend {other:?}; use auto, yandex, yahoo, brave, startpage, mojeek, wikipedia, grokipedia, html, lite, api"
        )),
    }
}

struct Candidate {
    url: String,
    domain: String,
}

/// Filter a raw search result URL: http(s), crawlable non-junk host, domain
/// allow/block policy, no assets/traps/utility pages; canonicalized.
fn filter_result(raw: &str, allow: &[String], block: &[String]) -> Option<Candidate> {
    let parsed = reqwest::Url::parse(raw).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    let host_key = host.trim_start_matches("www.");
    if !crawler::is_crawlable_host(host_key) {
        return None;
    }
    let domain = normalize_domain_pattern(host_key);
    if domain.is_empty() || !domain_allowed(&domain, allow, block) {
        return None;
    }
    if crawl_policy::is_asset_extension(&parsed)
        || crawl_policy::is_utility_path(&parsed).is_some()
        || crawl_policy::path_trap_reason(&parsed).is_some()
        || crawl_policy::query_trap_reason(&parsed).is_some()
    {
        return None;
    }
    let canon = crawler::canonicalize_url(parsed.as_str())?;
    if !canon.starts_with("http://") && !canon.starts_with("https://") {
        return None;
    }
    Some(Candidate { url: canon, domain })
}

/// Filter, canonicalize and dedupe raw ddgs results into frontier candidates.
pub fn parse_results(
    raw: &[TextResult],
    query: &str,
    allow: &[String],
    block: &[String],
) -> Vec<DiscoveryResult> {
    parse_results_safe(raw, query, allow, block, false)
}

/// Same as [`parse_results`], optionally dropping results that the Safe
/// Search classifier flags as adult/violent/immoral.
pub fn parse_results_safe(
    raw: &[TextResult],
    query: &str,
    allow: &[String],
    block: &[String],
    safe_search: bool,
) -> Vec<DiscoveryResult> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in raw {
        let link = item.href.trim();
        if link.is_empty() {
            continue;
        }
        let Some(candidate) = filter_result(link, allow, block) else {
            continue;
        };
        if !seen.insert(candidate.url.clone()) {
            continue;
        }
        let title: String = item.title.trim().chars().take(240).collect();
        let snippet: String = item.body.trim().chars().take(500).collect();
        if safe_search
            && crate::safe_search::is_unsafe_result(
                &title,
                &candidate.url,
                &candidate.domain,
                &snippet,
            )
        {
            continue;
        }
        out.push(DiscoveryResult {
            url: candidate.url,
            domain: candidate.domain,
            title,
            snippet,
            query: query.to_string(),
        });
    }
    out
}

fn clean_query(raw: &str) -> Option<String> {
    let q = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars = q.chars().count();
    if chars < 2 || chars > 80 {
        return None;
    }
    if !q.chars().any(|c| c.is_alphanumeric()) {
        return None;
    }
    Some(q)
}

/// Plan the next discovery query: under-served user searches first, then
/// popular searches, then curated Persian topics. Rounds rotate by cursor so
/// repeated ticks keep discovering new corners of the web.
pub fn plan_queries(gaps: &[String], popular: &[String], cursor: usize, limit: usize) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |raw: &str| {
        if let Some(q) = clean_query(raw) {
            let key = q.to_lowercase();
            if seen.insert(key) {
                all.push(q);
            }
        }
    };
    for g in gaps {
        push(g);
    }
    for p in popular {
        push(p);
    }
    for s in SEED_QUERIES {
        push(s);
    }
    if all.is_empty() {
        return Vec::new();
    }
    let start = cursor % all.len();
    let n = limit.min(all.len());
    (0..n)
        .map(|i| all[(start + i) % all.len()].clone())
        .collect()
}

fn meta_u64(store: &Store, key: &str) -> u64 {
    store
        .meta_get(key)
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

fn utc_day(now: u64) -> u64 {
    now / 86_400
}

fn quota_used_today(store: &Store, now: u64) -> usize {
    let day = utc_day(now);
    if meta_u64(store, META_DAY) == day {
        meta_u64(store, META_DAY_USED) as usize
    } else {
        0
    }
}

/// Result of asking whether a discovery run is due.
#[derive(Debug, Clone, PartialEq)]
pub enum Begin {
    /// A query is due; the attempt/quota/cursor have been reserved.
    Run(String),
    /// Not due yet (throttle, daily cap, no planned queries). The string is a
    /// short machine-ish reason useful for status/debugging.
    Skip(String),
}

/// Check throttle + daily quota and reserve one search query for this tick.
/// The caller must perform the network call and then call [`finish`].
pub fn begin(store: &Store, cfg: &DiscoveryConfig, now: u64) -> Begin {
    let last_attempt = meta_u64(store, META_LAST_ATTEMPT);
    if last_attempt > 0 && now < last_attempt.saturating_add(cfg.interval_secs) {
        return Begin::Skip("throttled".into());
    }
    let day = utc_day(now);
    let used = quota_used_today(store, now);
    if used >= cfg.daily_limit {
        return Begin::Skip("daily quota reached".into());
    }
    let gaps = store.gap_queries(24);
    let popular = store.popular_queries(16);
    let cursor = meta_u64(store, META_CURSOR) as usize;
    let queries = plan_queries(&gaps, &popular, cursor, 1);
    let Some(query) = queries.into_iter().next() else {
        return Begin::Skip("no queries planned".into());
    };
    store.meta_set(META_LAST_ATTEMPT, &now.to_string());
    store.meta_set(META_LAST_QUERY, &query);
    store.meta_set(META_LAST_ERROR, "");
    store.meta_set(META_CURSOR, &(cursor as u64 + 1).to_string());
    store.meta_set(META_DAY, &day.to_string());
    store.meta_set(META_DAY_USED, &(used + 1).to_string());
    store.meta_set(META_TOTAL_QUERIES, &(meta_u64(store, META_TOTAL_QUERIES) + 1).to_string());
    Begin::Run(query)
}

/// Record the outcome of a reserved run: number of filtered results and how
/// many new/requeued frontier rows were accepted, or a search error message.
pub fn finish(
    store: &Store,
    results: usize,
    queued: usize,
    error: Option<&str>,
    now: u64,
) {
    store.meta_set(META_LAST_RUN, &now.to_string());
    store.meta_set(
        META_TOTAL_RESULTS,
        &(meta_u64(store, META_TOTAL_RESULTS) + results as u64).to_string(),
    );
    store.meta_set(
        META_TOTAL_QUEUED,
        &(meta_u64(store, META_TOTAL_QUEUED) + queued as u64).to_string(),
    );
    store.meta_set(META_LAST_ERROR, error.unwrap_or(""));
}

/// Run one keyless web search via the `ddgs` Rust library and return filtered,
/// deduplicated candidates. Tries the configured backend chain within the
/// overall timeout budget; stops as soon as enough filtered results are found.
pub async fn search_web(
    cfg: &DiscoveryConfig,
    query: &str,
    allow: &[String],
    block: &[String],
    safe_search: bool,
) -> Result<Vec<DiscoveryResult>, String> {
    let chain = backend_chain(&cfg.backend)?;
    let max = cfg.results_per_query.clamp(1, MAX_RESULTS_PER_QUERY);
    let client = Ddgs::new().map_err(|e| format!("web search client error: {e}"))?;
    let deadline =
        tokio::time::Instant::now() + Duration::from_secs(cfg.timeout_secs.clamp(5, 120));
    let mut out: Vec<DiscoveryResult> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut errors: Vec<String> = Vec::new();
    let mut any_ok = false;
    // Search engines return ~7-15 results per page. Paginate each backend
    // (up to 4 pages) until the requested 20-30 unique results are collected
    // or the overall deadline is reached, so rescue/discovery always supply a
    // Google-like result count to the crawler.
    const MAX_PAGES_PER_BACKEND: usize = 4;
    'chain: for (label, backend) in chain {
        if out.len() >= max {
            break;
        }
        for page in 1..=MAX_PAGES_PER_BACKEND {
            if out.len() >= max {
                break;
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                errors.push("timeout".into());
                break 'chain;
            }
            let call_timeout = remaining.min(Duration::from_secs(12));
            let options = TextOptions::default()
                .max_results(max)
                .backend(backend)
                .page(page)
                .safesearch(if safe_search {
                    SafeSearch::On
                } else {
                    SafeSearch::Off
                });
            match tokio::time::timeout(call_timeout, client.text_with_options(query, options)).await
            {
                Ok(Ok(raw)) => {
                    any_ok = true;
                    let before = out.len();
                    for item in parse_results_safe(&raw, query, allow, block, safe_search) {
                        if seen.insert(item.url.clone()) {
                            out.push(item);
                            if out.len() >= max {
                                break;
                            }
                        }
                    }
                    if out.len() == before {
                        // No new unique results on this page; deeper pages of
                        // the same backend are unlikely to help.
                        break;
                    }
                }
                Ok(Err(e)) => {
                    errors.push(format!("{label}[p{page}]: {e}"));
                    break;
                }
                Err(_) => {
                    errors.push(format!("{label}[p{page}]: timed out"));
                    break;
                }
            }
        }
    }
    if !out.is_empty() {
        return Ok(out);
    }
    if any_ok {
        return Err("no filtered web search results found".into());
    }
    let detail: String = errors.join("; ").chars().take(400).collect();
    Err(format!("web search failed: {detail}"))
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct DiscoveryStatus {
    pub enabled: bool,
    pub backend: String,
    pub interval_secs: u64,
    pub daily_limit: usize,
    pub queries_today: usize,
    pub results_per_query: usize,
    pub last_attempt_unix: u64,
    pub last_run_unix: u64,
    pub last_query: String,
    pub last_error: String,
    pub total_queries: u64,
    pub total_results: u64,
    pub total_queued: u64,
}

/// Status block shown in the admin panel and `/api/v1/admin/crawl/status`.
pub fn status(store: &Store, enabled: bool, cfg: &DiscoveryConfig, now: u64) -> DiscoveryStatus {
    DiscoveryStatus {
        enabled,
        backend: if cfg.backend.is_empty() {
            "auto".into()
        } else {
            cfg.backend.clone()
        },
        interval_secs: cfg.interval_secs,
        daily_limit: cfg.daily_limit,
        queries_today: quota_used_today(store, now),
        results_per_query: cfg.results_per_query,
        last_attempt_unix: meta_u64(store, META_LAST_ATTEMPT),
        last_run_unix: meta_u64(store, META_LAST_RUN),
        last_query: store.meta_get(META_LAST_QUERY).unwrap_or_default(),
        last_error: store.meta_get(META_LAST_ERROR).unwrap_or_default(),
        total_queries: meta_u64(store, META_TOTAL_QUERIES),
        total_results: meta_u64(store, META_TOTAL_RESULTS),
        total_queued: meta_u64(store, META_TOTAL_QUEUED),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> DiscoveryConfig {
        DiscoveryConfig {
            interval_secs: 600,
            daily_limit: 2,
            results_per_query: 10,
            backend: "auto".into(),
            timeout_secs: 25,
        }
    }

    fn raw(href: &str, title: &str, body: &str) -> TextResult {
        TextResult {
            title: title.into(),
            href: href.into(),
            body: body.into(),
        }
    }

    #[test]
    fn defaults_request_20_to_30_results_with_long_enough_timeout() {
        assert_eq!(DiscoveryConfig::default().results_per_query, 30);
        assert!(DEFAULT_RESULTS_PER_QUERY >= 20 && DEFAULT_RESULTS_PER_QUERY <= 30);
        assert!(DiscoveryConfig::default().timeout_secs >= 35);
        assert_eq!(MAX_RESULTS_PER_QUERY, 30);
    }

    #[test]
    fn backend_chain_is_keyless_and_never_google() {
        let chain = backend_chain("auto").unwrap();
        assert_eq!(chain.first().map(|x| x.0), Some("yandex"));
        assert!(chain.iter().any(|x| x.0 == "yahoo"));
        assert!(chain.iter().any(|x| x.0 == "brave"));
        assert!(chain.iter().any(|x| x.1 == TextBackend::Lite));
        assert!(chain.iter().all(|x| x.1 != TextBackend::Google));
        assert!(chain.iter().all(|x| x.1 != TextBackend::All));
        assert_eq!(backend_chain("yandex").unwrap().len(), 1);
        assert_eq!(backend_chain("ddg").unwrap()[0].1, TextBackend::Html);
        assert!(backend_chain("google").is_err());
        assert!(backend_chain("all").is_err());
        assert!(backend_chain("unknown-engine").is_err());
    }

    #[test]
    fn parse_results_safe_drops_unsafe_when_safe_search_on() {
        let raw_results = vec![
            raw("https://news.ir/story/1", "خبر علمی", "متن سالم"),
            raw("https://adult.example/video", "فیلم سکس", "پورنوگرافی"),
        ];
        let allow: Vec<String> = Vec::new();
        let block: Vec<String> = Vec::new();
        let open = parse_results_safe(&raw_results, "خبر", &allow, &block, false);
        assert_eq!(open.len(), 2);
        let safe = parse_results_safe(&raw_results, "خبر", &allow, &block, true);
        assert_eq!(safe.len(), 1);
        assert_eq!(safe[0].domain, "news.ir");
    }

    #[test]
    fn parse_results_filters_junk_assets_policy() {
        let raw_results = vec![
            raw("https://example.ir/news/1", "خبر", "متن"),
            raw("https://www.example.ir/news/1#frag", "dup", ""),
            raw("https://twitter.com/x/status/1", "junk", ""),
            raw("https://cdn.example.ir/img.jpg", "asset", ""),
            raw("https://blocked.ir/page", "blocked", ""),
            raw("https://private.ir/page", "not allowed", ""),
            raw("http://127.0.0.1/x", "local", ""),
        ];
        let allow = vec!["example.ir".to_string(), "blocked.ir".to_string()];
        let block = vec!["blocked.ir".to_string()];
        let items = parse_results(&raw_results, "خبر", &allow, &block);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].domain, "example.ir");
        assert!(items[0].url.contains("/news/1"));
        assert!(!items[0].url.contains('#'));
        assert_eq!(items[0].query, "خبر");
    }

    #[test]
    fn query_plan_prefers_gaps_then_popular_then_seeds_and_rotates() {
        let gaps = vec!["  هوش مصنوعی  ".to_string(), "x".to_string()];
        let popular = vec!["هوش مصنوعی".to_string(), "بورس".to_string()];
        let first = plan_queries(&gaps, &popular, 0, 3);
        assert_eq!(first[0], "هوش مصنوعی");
        assert_eq!(first[1], "بورس");
        assert_eq!(first[2], SEED_QUERIES[0]);
        let rotated = plan_queries(&gaps, &popular, 1, 2);
        assert_eq!(rotated[0], "بورس");
        assert_eq!(rotated[1], SEED_QUERIES[0]);
    }

    #[test]
    fn begin_throttles_and_enforces_daily_quota() {
        let store = Store::open_in_memory().unwrap();
        let c = cfg();
        assert_eq!(begin(&store, &c, 1_000_000), Begin::Run(SEED_QUERIES[0].to_string()));
        // Within interval -> skipped.
        assert_eq!(begin(&store, &c, 1_000_100), Begin::Skip("throttled".into()));
        // Next interval -> second query allowed (daily limit 2).
        let second = begin(&store, &c, 1_000_700);
        assert!(matches!(second, Begin::Run(_)));
        // Daily quota now exhausted.
        assert_eq!(
            begin(&store, &c, 1_002_000),
            Begin::Skip("daily quota reached".into())
        );
        // Next UTC day resets quota.
        let next_day = (utc_day(1_000_000) + 1) * 86_400 + 10;
        assert!(matches!(begin(&store, &c, next_day), Begin::Run(_)));
    }

    #[test]
    fn finish_and_status_track_totals_and_errors() {
        let store = Store::open_in_memory().unwrap();
        let c = cfg();
        let now = 1_700_000_000u64;
        let _ = begin(&store, &c, now);
        finish(&store, 4, 3, None, now + 1);
        let st = status(&store, true, &c, now + 2);
        assert!(st.enabled);
        assert_eq!(st.backend, "auto");
        assert_eq!(st.interval_secs, 600);
        assert_eq!(st.daily_limit, 2);
        assert_eq!(st.queries_today, 1);
        assert_eq!(st.last_query, SEED_QUERIES[0]);
        assert_eq!(st.last_run_unix, now + 1);
        assert_eq!(st.total_queries, 1);
        assert_eq!(st.total_results, 4);
        assert_eq!(st.total_queued, 3);
        assert!(st.last_error.is_empty());
        finish(&store, 0, 0, Some("web search failed: boom"), now + 2);
        let st = status(&store, false, &c, now + 3);
        assert!(!st.enabled);
        assert_eq!(st.last_error, "web search failed: boom");
        assert_eq!(st.total_results, 4);
    }
}
