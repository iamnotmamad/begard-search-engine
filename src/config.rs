//! Runtime configuration shared by the server, CLI and background agents.
//!
//! Loads `.env` (no external crate needed) from the repo root and exposes
//! typed config structs. Real environment variables always win over `.env`
//! values.

use std::collections::BTreeMap;
use std::path::Path;

/// Parse a `.env` text into key/value pairs. Supports comments, `export`,
/// single/double-quoted values and a trailing `# comment` after unquoted
/// values. Empty lines are ignored.
pub fn parse_dotenv_str(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for raw_line in text.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("export ") {
            line = rest.trim();
        }
        let Some(eq) = line.find('=') else { continue };
        let key = line[..eq].trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let raw_val = line[eq + 1..].trim();
        let val = if let Some(rest) = raw_val.strip_prefix('"') {
            match rest.find('"') {
                Some(end) => rest[..end].to_string(),
                None => rest.to_string(),
            }
        } else if let Some(rest) = raw_val.strip_prefix('\'') {
            match rest.find('\'') {
                Some(end) => rest[..end].to_string(),
                None => rest.to_string(),
            }
        } else if let Some(hash) = raw_val.find(" #") {
            raw_val[..hash].trim().to_string()
        } else {
            raw_val.to_string()
        };
        out.insert(key.to_string(), val);
    }
    out
}

/// Load `.env` files from the working directory and `../.env`.
/// Never overwrites a variable that is already set in the process env.
pub fn load_dotenv() {
    let candidates = [".env", "../.env"];
    let mut seen = std::collections::HashSet::new();
    for cand in candidates {
        let p = Path::new(cand);
        let Ok(canon) = std::fs::canonicalize(p) else { continue };
        if !seen.insert(canon.clone()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&canon) else { continue };
        for (k, v) in parse_dotenv_str(&text) {
            if std::env::var_os(&k).is_none() {
                std::env::set_var(k, v);
            }
        }
    }
}

pub fn env_string(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default.to_string())
}

pub fn env_bool(key: &str, default: bool) -> bool {
    match std::env::var(key) {
        Ok(v) => {
            let t = v.trim().to_ascii_lowercase();
            !(t == "0" || t == "false" || t == "no" || t == "off" || t.is_empty())
        }
        Err(_) => default,
    }
}

/// Parse a boolean env var if present (returns None when unset/empty).
pub fn env_bool_opt(key: &str) -> Option<bool> {
    std::env::var(key).ok().and_then(|v| {
        let t = v.trim().to_ascii_lowercase();
        if t.is_empty() {
            None
        } else {
            Some(!(t == "0" || t == "false" || t == "no" || t == "off"))
        }
    })
}

pub fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(default)
}

pub fn env_u64(key: &str, default: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(default)
}

/// Sorter AI agent configuration (OpenAI-compatible chat-completions API).
#[derive(Debug, Clone)]
pub struct SorterConfig {
    pub enabled: bool,
    pub api_type: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub provider: String,
    pub interval_secs: u64,
    pub batch_size: usize,
    pub timeout_secs: u64,
    /// Also grow the lexicon automatically from Google/MyMemory without AI.
    pub auto_lexicon: bool,
    pub translate_providers: Vec<String>,
}

impl Default for SorterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            api_type: "openai".into(),
            base_url: "http://localhost:20128/v1".into(),
            api_key: String::new(),
            model: "oc/deepseek-v4.1-flash-free".into(),
            provider: "oc".into(),
            interval_secs: 60,
            batch_size: 8,
            timeout_secs: 90,
            auto_lexicon: false,
            translate_providers: vec!["google".into(), "mymemory".into()],
        }
    }
}

impl SorterConfig {
    pub fn from_env() -> Self {
        let d = Self::default();
        let providers = env_string("BEGARD_TRANSLATE_PROVIDERS", &d.translate_providers.join(","))
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        Self {
            enabled: env_bool(
                "SORTER_AGENT_ENABLED",
                env_bool("BEGARD_SORTER_AGENT", d.enabled),
            ),
            api_type: env_string("SORTER_AGENT_API_TYPE", &d.api_type).to_ascii_lowercase(),
            base_url: env_string("SORTER_AGENT_BASE_URL", &d.base_url)
                .trim_end_matches('/')
                .to_string(),
            api_key: env_string("SORTER_AGENT_API_KEY", ""),
            model: env_string("SORTER_AGENT_MODEL", &d.model),
            provider: env_string("SORTER_AGENT_PROVIDER", &d.provider),
            interval_secs: env_u64("SORTER_AGENT_INTERVAL_SECS", d.interval_secs).max(5),
            batch_size: env_usize("SORTER_AGENT_BATCH", d.batch_size).clamp(1, 32),
            timeout_secs: env_u64("SORTER_AGENT_TIMEOUT_SECS", d.timeout_secs).clamp(5, 300),
            auto_lexicon: env_bool("BEGARD_AUTO_LEXICON", d.auto_lexicon),
            translate_providers: if providers.is_empty() {
                d.translate_providers
            } else {
                providers
            },
        }
    }

    pub fn chat_completions_url(&self) -> String {
        format!("{}/chat/completions", self.base_url.trim_end_matches('/'))
    }

    /// Safe description for logs / APIs (never exposes the API key).
    pub fn public_info(&self) -> serde_json::Value {
        serde_json::json!({
            "enabled": self.enabled,
            "api_type": self.api_type,
            "base_url": self.base_url,
            "model": self.model,
            "provider": self.provider,
            "interval_secs": self.interval_secs,
            "batch_size": self.batch_size,
            "api_key_set": !self.api_key.is_empty(),
            "auto_lexicon": self.auto_lexicon,
            "translate_providers": self.translate_providers,
        })
    }
}

/// AI answer agent configuration (AI Overview + AI Mode chat).
///
/// Uses its own `AI_AGENT_*` environment variables, falling back to the
/// sorter agent's credentials so a single local endpoint config powers both.
#[derive(Debug, Clone)]
pub struct AiConfig {
    pub enabled: bool,
    pub api_type: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub provider: String,
    pub timeout_secs: u64,
    /// Maximum retrieved sources fed to the model.
    pub max_sources: usize,
    /// Artificial delay per fallback streamed chunk (ms) for a smooth reveal.
    pub stream_delay_ms: u64,
    /// Answer style: `balanced`, `concise`, `detailed`.
    pub style: String,
    /// Whether to cache non-streaming overview answers in SQLite.
    pub cache_enabled: bool,
    /// Whether the agent may fast-fetch top source pages for a grounded answer.
    pub web_fetch: bool,
    /// Overall budget for concurrent source fetches (ms).
    pub fetch_timeout_ms: u64,
    /// UI "AI sorting" option: after the search algorithm, send the top 50
    /// results as JSON to the model and reorder them by relevance.
    pub ai_sort: bool,
    /// Timeout for the AI sorting request (seconds).
    pub sort_timeout_secs: u64,
    /// When AI sorting judges the local first page irrelevant (or zero hits),
    /// run keyless external web search (`ddgs`), crawl/index the new pages
    /// synchronously and re-run the local search before answering.
    pub rescue: bool,
    /// Maximum external pages crawled per rescue (default 24, max 30).
    pub rescue_max_pages: usize,
    /// When a search returns fewer local results than this, the result-sorting
    /// agent also runs the keyless external search + crawl/index rescue.
    pub rescue_min_results: usize,
    /// Per-page crawl timeout for rescue (seconds).
    pub rescue_timeout_secs: u64,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            // User-facing AI (AI Overview + AI Mode) is OFF by default and
            // must be enabled explicitly with `--search-agent` (or env).
            enabled: false,
            api_type: "openai".into(),
            base_url: "http://localhost:20128/v1".into(),
            api_key: String::new(),
            model: "oc/deepseek-v4.1-flash-free".into(),
            provider: "oc".into(),
            timeout_secs: 90,
            max_sources: 3,
            stream_delay_ms: 12,
            style: "balanced".into(),
            cache_enabled: true,
            web_fetch: true,
            fetch_timeout_ms: 3500,
            ai_sort: false,
            sort_timeout_secs: 12,
            rescue: true,
            rescue_max_pages: 24,
            rescue_min_results: 5,
            rescue_timeout_secs: 12,
        }
    }
}

impl AiConfig {
    pub fn from_env() -> Self {
        let d = Self::default();
        let sorter = SorterConfig::from_env();
        let pick = |primary: &str, fallback: &str, default: &str| -> String {
            let a = env_string(primary, "");
            if !a.is_empty() {
                return a;
            }
            let b = env_string(fallback, "");
            if !b.is_empty() {
                return b;
            }
            default.to_string()
        };
        let style = env_string("AI_AGENT_STYLE", &d.style).to_ascii_lowercase();
        Self {
            enabled: env_bool("AI_AGENT_ENABLED", d.enabled),
            api_type: env_string("AI_AGENT_API_TYPE", &d.api_type).to_ascii_lowercase(),
            base_url: pick("AI_AGENT_BASE_URL", "SORTER_AGENT_BASE_URL", &d.base_url)
                .trim_end_matches('/')
                .to_string(),
            api_key: if !env_string("AI_AGENT_API_KEY", "").is_empty() {
                env_string("AI_AGENT_API_KEY", "")
            } else {
                sorter.api_key.clone()
            },
            model: pick("AI_AGENT_MODEL", "SORTER_AGENT_MODEL", &d.model),
            provider: pick("AI_AGENT_PROVIDER", "SORTER_AGENT_PROVIDER", &d.provider),
            timeout_secs: env_u64("AI_AGENT_TIMEOUT_SECS", d.timeout_secs).clamp(5, 300),
            max_sources: env_usize("AI_AGENT_MAX_SOURCES", d.max_sources).clamp(1, 12),
            stream_delay_ms: env_u64("AI_AGENT_STREAM_DELAY_MS", d.stream_delay_ms).min(200),
            style: match style.as_str() {
                "concise" | "detailed" | "balanced" => style,
                _ => d.style,
            },
            cache_enabled: env_bool("AI_AGENT_CACHE", d.cache_enabled),
            web_fetch: env_bool("AI_AGENT_WEB_FETCH", d.web_fetch),
            fetch_timeout_ms: env_u64("AI_AGENT_FETCH_TIMEOUT_MS", d.fetch_timeout_ms)
                .clamp(800, 15000),
            ai_sort: env_bool("AI_AGENT_SORT_ENABLED", d.ai_sort),
            sort_timeout_secs: env_u64("AI_AGENT_SORT_TIMEOUT_SECS", d.sort_timeout_secs)
                .clamp(3, 120),
            rescue: env_bool("AI_AGENT_RESCUE_ENABLED", d.rescue),
            rescue_max_pages: env_usize("AI_AGENT_RESCUE_MAX_PAGES", d.rescue_max_pages)
                .clamp(1, 30),
            rescue_min_results: env_usize(
                "AI_AGENT_RESCUE_MIN_RESULTS",
                d.rescue_min_results,
            )
            .clamp(0, 50),
            rescue_timeout_secs: env_u64(
                "AI_AGENT_RESCUE_TIMEOUT_SECS",
                d.rescue_timeout_secs,
            )
            .clamp(3, 45),
        }
    }

    pub fn chat_completions_url(&self) -> String {
        format!("{}/chat/completions", self.base_url.trim_end_matches('/'))
    }

    pub fn public_info(&self) -> serde_json::Value {
        serde_json::json!({
            "enabled": self.enabled,
            "api_type": self.api_type,
            "base_url": self.base_url,
            "model": self.model,
            "provider": self.provider,
            "api_key_set": !self.api_key.is_empty(),
            "max_sources": self.max_sources,
            "style": self.style,
            "cache_enabled": self.cache_enabled,
            "web_fetch": self.web_fetch,
            "fetch_timeout_ms": self.fetch_timeout_ms,
            "ai_sort": self.ai_sort,
            "sort_timeout_secs": self.sort_timeout_secs,
            "rescue": self.rescue,
            "rescue_max_pages": self.rescue_max_pages,
            "rescue_min_results": self.rescue_min_results,
            "rescue_timeout_secs": self.rescue_timeout_secs,
        })
    }
}

/// Unified result-quality / result-sorting background agent configuration.
///
/// The agent scans recent low-hit / weak-result queries, runs the deterministic
/// quality gate (with optional LLM assessment) and triggers the keyless
/// external search + crawl/index rescue to raise result quality toward
/// Google-level relevance. It is OFF by default; enable with `--result-agent`
/// or `RESULT_AGENT_ENABLED=true`. It works deterministically with no LLM.
#[derive(Debug, Clone)]
pub struct ResultAgentConfig {
    pub enabled: bool,
    pub interval_secs: u64,
    pub max_queries: usize,
    /// Queries with fewer recent hits than this are considered weak.
    pub weak_hits: usize,
}

impl Default for ResultAgentConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_secs: 180,
            max_queries: 3,
            weak_hits: 3,
        }
    }
}

impl ResultAgentConfig {
    pub fn from_env() -> Self {
        let d = Self::default();
        Self {
            enabled: env_bool("RESULT_AGENT_ENABLED", d.enabled),
            interval_secs: env_u64("RESULT_AGENT_INTERVAL_SECS", d.interval_secs)
                .clamp(30, 86_400),
            max_queries: env_usize("RESULT_AGENT_MAX_QUERIES", d.max_queries).clamp(1, 12),
            weak_hits: env_usize("RESULT_AGENT_WEAK_HITS", d.weak_hits).clamp(1, 20),
        }
    }

    pub fn public_info(&self) -> serde_json::Value {
        serde_json::json!({
            "enabled": self.enabled,
            "interval_secs": self.interval_secs,
            "max_queries": self.max_queries,
            "weak_hits": self.weak_hits,
        })
    }
}

/// Legacy finder-helper agent configuration (model discovery, benchmark and
/// suggestions feeding the sorter/index-management agent + SQLite store).
///
/// OFF by default; enable explicitly with `--finder-helper-agent` (or env
/// `FINDER_HELPER_AGENT_ENABLED=true`). Credentials/endpoint default to the
/// sorter agent's OpenAI-compatible configuration so one local endpoint can
/// serve both.
#[derive(Debug, Clone)]
pub struct FinderHelperConfig {
    pub enabled: bool,
    pub api_type: String,
    pub base_url: String,
    pub api_key: String,
    pub provider: String,
    /// Model currently configured for the sorter/index agent (always a
    /// benchmark candidate and fallback suggestion).
    pub preferred_model: String,
    pub interval_secs: u64,
    pub timeout_secs: u64,
    pub max_models: usize,
}

impl Default for FinderHelperConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            api_type: "openai".into(),
            base_url: "http://localhost:20128/v1".into(),
            api_key: String::new(),
            provider: "oc".into(),
            preferred_model: "oc/deepseek-v4.1-flash-free".into(),
            interval_secs: 300,
            timeout_secs: 45,
            max_models: 8,
        }
    }
}

impl FinderHelperConfig {
    pub fn from_env() -> Self {
        let d = Self::default();
        let sorter = SorterConfig::from_env();
        let api_type = env_string("FINDER_HELPER_AGENT_API_TYPE", &d.api_type).to_ascii_lowercase();
        let base_url = env_string(
            "FINDER_HELPER_AGENT_BASE_URL",
            &sorter.base_url,
        )
        .trim_end_matches('/')
        .to_string();
        let api_key = env_string("FINDER_HELPER_AGENT_API_KEY", "");
        let api_key = if api_key.is_empty() {
            if sorter.api_key.is_empty() {
                env_string("SORTER_AGENT_API_KEY", "")
            } else {
                sorter.api_key.clone()
            }
        } else {
            api_key
        };
        let provider = env_string("FINDER_HELPER_AGENT_PROVIDER", &sorter.provider);
        let preferred_model = env_string(
            "FINDER_HELPER_AGENT_MODEL",
            &sorter.model,
        );
        Self {
            enabled: env_bool(
                "FINDER_HELPER_AGENT_ENABLED",
                env_bool("BEGARD_FINDER_HELPER_AGENT", d.enabled),
            ),
            api_type,
            base_url,
            api_key,
            provider,
            preferred_model,
            interval_secs: env_u64("FINDER_HELPER_AGENT_INTERVAL_SECS", d.interval_secs).max(10),
            timeout_secs: env_u64("FINDER_HELPER_AGENT_TIMEOUT_SECS", d.timeout_secs).clamp(5, 300),
            max_models: env_usize("FINDER_HELPER_AGENT_MAX_MODELS", d.max_models).clamp(1, 32),
        }
    }

    pub fn models_url(&self) -> String {
        format!("{}/models", self.base_url.trim_end_matches('/'))
    }

    pub fn chat_completions_url(&self) -> String {
        format!("{}/chat/completions", self.base_url.trim_end_matches('/'))
    }

    /// Safe description for logs / APIs (never exposes the API key).
    pub fn public_info(&self) -> serde_json::Value {
        serde_json::json!({
            "enabled": self.enabled,
            "api_type": self.api_type,
            "base_url": self.base_url,
            "provider": self.provider,
            "preferred_model": self.preferred_model,
            "interval_secs": self.interval_secs,
            "timeout_secs": self.timeout_secs,
            "max_models": self.max_models,
            "models_url": self.models_url(),
            "api_key_set": !self.api_key.is_empty(),
        })
    }
}

/// Parallel crawler worker pool configuration.
///
/// The crawler runs a role-split worker pool (default 500 concurrent workers):
/// * `new_site` workers discover and fetch new sites from external outlinks/seeds,
/// * `main_section` workers fetch top-level sections (`/main`, `/news`, `/blog`),
/// * `misc_page` workers follow deep/news pagination pages (`/news/pageN`, articles).
///
/// Combined with distinct-site wave claims (one URL per site first) one wave
/// reaches ~500 different websites at once. Streaming response bodies and 6k
/// character document caps keep 500 in-flight requests inside a 4GB RAM budget.
#[derive(Debug, Clone)]
pub struct CrawlerWorkersConfig {
    pub workers: usize,
    pub new_site: usize,
    pub main_section: usize,
    pub misc_page: usize,
}

impl Default for CrawlerWorkersConfig {
    fn default() -> Self {
        Self {
            workers: 500,
            new_site: 150,
            main_section: 250,
            misc_page: 100,
        }
    }
}

impl CrawlerWorkersConfig {
    pub fn from_env() -> Self {
        let d = Self::default();
        let workers = env_usize("CRAWLER_WORKERS", d.workers).clamp(1, 1024);
        let has_roles = std::env::var_os("CRAWLER_NEW_SITE_WORKERS").is_some()
            || std::env::var_os("CRAWLER_MAIN_SECTION_WORKERS").is_some()
            || std::env::var_os("CRAWLER_MISC_PAGE_WORKERS").is_some();
        let (new_site, main_section, misc_page) = if has_roles {
            (
                env_usize("CRAWLER_NEW_SITE_WORKERS", d.new_site),
                env_usize("CRAWLER_MAIN_SECTION_WORKERS", d.main_section),
                env_usize("CRAWLER_MISC_PAGE_WORKERS", d.misc_page),
            )
        } else if std::env::var_os("CRAWLER_WORKERS").is_some() {
            // Scale the default 30% / 50% / 20% split to a custom pool size.
            let ns = ((workers as f64) * 0.30).round() as usize;
            let misc = ((workers as f64) * 0.20).round() as usize;
            (ns.clamp(1, workers), workers.saturating_sub(ns + misc), misc)
        } else {
            (d.new_site, d.main_section, d.misc_page)
        };
        Self {
            workers,
            new_site,
            main_section,
            misc_page,
        }
    }

    pub fn public_info(&self) -> serde_json::Value {
        serde_json::json!({
            "workers": self.workers,
            "new_site_workers": self.new_site,
            "main_section_workers": self.main_section,
            "misc_page_workers": self.misc_page,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crawler_worker_defaults_are_500_with_150_250_100_split() {
        let c = CrawlerWorkersConfig::default();
        assert_eq!(c.workers, 500);
        assert_eq!(c.new_site, 150);
        assert_eq!(c.main_section, 250);
        assert_eq!(c.misc_page, 100);
        assert_eq!(c.public_info()["workers"], 500);
    }

    #[test]
    fn dotenv_parser_handles_quotes_comments_export() {
        let map = parse_dotenv_str(
            "# comment\nA=1\nexport B = \"two words\"\nC='three # not comment' # trailing\nD=http://localhost:20128/v1 # url comment\nE=\n",
        );
        assert_eq!(map.get("A").unwrap(), "1");
        assert_eq!(map.get("B").unwrap(), "two words");
        assert_eq!(map.get("C").unwrap(), "three # not comment");
        assert_eq!(map.get("D").unwrap(), "http://localhost:20128/v1");
        assert_eq!(map.get("E").unwrap(), "");
    }

    #[test]
    fn sorter_defaults_match_requested_local_config() {
        let d = SorterConfig::default();
        assert_eq!(d.api_type, "openai");
        assert_eq!(d.base_url, "http://localhost:20128/v1");
        assert_eq!(d.model, "oc/deepseek-v4.1-flash-free");
        assert_eq!(d.provider, "oc");
        assert_eq!(d.chat_completions_url(), "http://localhost:20128/v1/chat/completions");
        let info = d.public_info();
        assert_eq!(info["model"], "oc/deepseek-v4.1-flash-free");
        assert!(info.get("api_key").is_none());
    }
    #[test]
    fn ai_and_finder_defaults_are_off_and_public_info_hides_keys() {
        let d = AiConfig::default();
        assert!(!d.enabled);
        assert_eq!(d.max_sources, 3);
        assert_eq!(d.chat_completions_url(), "http://localhost:20128/v1/chat/completions");
        let info = d.public_info();
        assert_eq!(info["enabled"], false);
        assert!(info.get("api_key").is_none());

        let s = SorterConfig::default();
        assert!(!s.enabled);
        assert!(!s.auto_lexicon);
        let f = FinderHelperConfig::default();
        assert!(!f.enabled);
        assert_eq!(f.max_models, 8);
    }

    #[test]
    fn rescue_defaults_supply_20_30_external_pages() {
        let d = AiConfig::default();
        assert_eq!(d.rescue_max_pages, 24);
        assert!(d.rescue_max_pages >= 20 && d.rescue_max_pages <= 30);
        assert_eq!(d.rescue_min_results, 5);
        assert!(d.rescue);
        let r = ResultAgentConfig::default();
        assert!(!r.enabled);
        assert_eq!(r.interval_secs, 180);
        assert_eq!(r.public_info()["enabled"], false);
    }
}