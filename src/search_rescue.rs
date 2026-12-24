//! Relevance-triggered external web-search rescue for AI sorting.
//!
//! When the AI sorting agent judges the local first page irrelevant (or the
//! local index has zero hits), the server uses the keyless `ddgs`-based
//! `web_discovery` search to find fresh pages, crawls them concurrently, adds
//! them incrementally to the live index, persists `docs.json` + SQLite, and
//! re-runs the local search over the refreshed corpus. Everything here is
//! Google-free and API-key-free, matching the rest of discovery.

use crate::crawler;
use crate::index::Doc;
use crate::web_discovery::DiscoveryResult;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Metadata reported in `SearchOut.web_rescue` when the external-search tool
/// ran while serving a search request.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WebRescueOut {
    pub used: bool,
    pub query: String,
    /// Raw keyless external results returned by `web_discovery::search_web`.
    pub external_results: usize,
    /// Pages selected for immediate crawling (deduped, unindexed).
    pub attempted: usize,
    /// New pages appended to the live index + persisted database.
    pub indexed: usize,
    /// Failed/empty URLs queued in the crawl frontier for background retry.
    pub queued: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
    pub took_ms: u64,
}

fn url_key(url: &str) -> String {
    crawler::canonicalize_url(url)
        .unwrap_or_else(|| url.to_string())
        .trim_end_matches('/')
        .to_lowercase()
}

/// Search operators removed when building a plain external-engine query.
const OPERATOR_PREFIXES: &[&str] = &[
    "site:",
    "domain:",
    "host:",
    "-site:",
    "-domain:",
    "-host:",
    "intitle:",
    "title:",
    "inurl:",
    "filetype:",
    "ext:",
    "lang:",
    "before:",
    "after:",
    "since:",
    "until:",
    "topic:",
    "cat:",
];

/// Explicit site/domain filters are intentionally not escalated: the user
/// asked for a specific site, so searching the open web makes no sense.
pub fn has_site_operator(raw: &str) -> bool {
    raw.split_whitespace().any(|w| {
        let l = w.to_lowercase();
        l.starts_with("site:")
            || l.starts_with("domain:")
            || l.starts_with("host:")
            || l.starts_with("-site:")
            || l.starts_with("-domain:")
            || l.starts_with("-host:")
    })
}

/// Build the external web-search query for a rescue: prefer the query hint
/// suggested by the AI sorter (its tool call argument), otherwise strip local
/// search operators from the user's query. Returns `None` for explicit site
/// filters or empty/operator-only input.
pub fn external_query(raw: &str, hint: Option<&str>) -> Option<String> {
    if has_site_operator(raw) {
        return None;
    }
    let text = match hint.map(|h| h.trim()).filter(|h| !h.is_empty()) {
        Some(h) => h.to_string(),
        None => raw
            .split_whitespace()
            .filter_map(|word| {
                let lower = word.to_lowercase();
                if OPERATOR_PREFIXES.iter().any(|p| lower.starts_with(p)) {
                    return None;
                }
                let cleaned = word.trim_matches('"').trim_start_matches('-');
                if cleaned.is_empty() {
                    None
                } else {
                    Some(cleaned.to_string())
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    };
    let text = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches('"')
        .trim()
        .to_string();
    if text.is_empty() || !text.chars().any(|c| c.is_alphanumeric()) {
        return None;
    }
    Some(text.chars().take(120).collect())
}

/// Pick up to `max` unindexed external results, preferring one page per
/// domain on the first pass (broad site coverage) and filling remaining slots
/// with other unindexed URLs from the same response. Preserves ddgs order.
pub fn pick_unindexed(
    items: &[DiscoveryResult],
    indexed: &HashSet<String>,
    max: usize,
) -> Vec<DiscoveryResult> {
    if max == 0 {
        return Vec::new();
    }
    let mut chosen: Vec<DiscoveryResult> = Vec::new();
    let mut chosen_urls: HashSet<String> = HashSet::new();
    let mut chosen_domains: HashSet<String> = HashSet::new();
    for item in items {
        if chosen.len() >= max {
            break;
        }
        let k = url_key(&item.url);
        if indexed.contains(&k) || chosen_urls.contains(&k) {
            continue;
        }
        if chosen_domains.insert(item.domain.clone()) {
            chosen_urls.insert(k);
            chosen.push(item.clone());
        }
    }
    if chosen.len() < max {
        for item in items {
            if chosen.len() >= max {
                break;
            }
            let k = url_key(&item.url);
            if indexed.contains(&k) || !chosen_urls.insert(k) {
                continue;
            }
            chosen.push(item.clone());
        }
    }
    chosen
}

/// Return clones of documents from `current` whose URL is not present in
/// `base`. Used by the auto-crawler to pick up rescue additions that landed
/// while its full index rebuild was running.
pub fn missing_docs(base: &[Doc], current: &[Doc]) -> Vec<Doc> {
    let known: HashSet<String> = base.iter().map(|d| url_key(&d.url)).collect();
    let mut seen = known;
    let mut out = Vec::new();
    for d in current {
        let k = url_key(&d.url);
        if !k.is_empty() && seen.insert(k) {
            out.push(d.clone());
        }
    }
    out
}

/// Merge documents from `current` whose URL is missing from `base` into
/// `base`, assigning fresh IDs when a rescued document's ID collides with an
/// ID already used by `base`. Used by the auto-crawler persistence phase so a
/// long-running crawl tick never overwrites pages added by search rescue.
pub fn merge_missing_docs(base: &mut Vec<Doc>, current: &[Doc]) -> usize {
    let mut known: HashSet<String> = base.iter().map(|d| url_key(&d.url)).collect();
    let mut used_ids: HashSet<usize> = base.iter().map(|d| d.id).collect();
    let mut next_id = used_ids.iter().copied().max().unwrap_or(0) + 1;
    let mut added = 0usize;
    for d in current {
        let k = url_key(&d.url);
        if k.is_empty() || !known.insert(k) {
            continue;
        }
        let mut copy = d.clone();
        if used_ids.contains(&copy.id) {
            copy.id = next_id;
            next_id += 1;
        }
        used_ids.insert(copy.id);
        base.push(copy);
        added += 1;
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_doc(id: usize, url: &str, title: &str) -> Doc {
        Doc {
            id,
            url: url.into(),
            domain: url
                .trim_start_matches("https://")
                .split('/')
                .next()
                .unwrap_or("")
                .into(),
            title: title.into(),
            meta_desc: String::new(),
            headings: String::new(),
            body: "متن نمونه".into(),
            lang: "fa".into(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        }
    }

    fn mk_result(url: &str, domain: &str) -> DiscoveryResult {
        DiscoveryResult {
            url: url.into(),
            domain: domain.into(),
            title: title_for(url),
            snippet: String::new(),
            query: "steam".into(),
        }
    }

    fn title_for(url: &str) -> String {
        format!("page {}", url)
    }

    #[test]
    fn external_query_prefers_hint_and_strips_operators() {
        assert_eq!(
            external_query("steam", Some("  steam launcher  ")).as_deref(),
            Some("steam launcher")
        );
        assert_eq!(
            external_query("intitle:steam -valve \"game store\"", None).as_deref(),
            Some("valve game store")
        );
        assert_eq!(external_query("site:example.ir steam", Some("steam")).as_deref(), None);
        assert_eq!(external_query("site:example.ir steam", None).as_deref(), None);
        assert_eq!(external_query("   ", None).as_deref(), None);
        assert_eq!(external_query("site:only", None).as_deref(), None);
    }

    #[test]
    fn pick_unindexed_prefers_domain_diversity_and_skips_known_urls() {
        let items = vec![
            mk_result("https://store.example/", "store.example"),
            mk_result("https://store.example/about", "store.example"),
            mk_result("https://wiki.example/steam", "wiki.example"),
            mk_result("https://news.example/a", "news.example"),
        ];
        let mut indexed: HashSet<String> = HashSet::new();
        indexed.insert(url_key("https://news.example/a/"));
        indexed.insert(url_key("https://store.example/"));
        let picked = pick_unindexed(&items, &indexed, 2);
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].url, "https://store.example/about");
        assert_eq!(picked[1].url, "https://wiki.example/steam");
        let picked3 = pick_unindexed(&items, &indexed, 3);
        assert_eq!(picked3.len(), 2);
    }

    #[test]
    fn merge_missing_docs_preserves_rescued_pages_and_fixes_ids() {
        let mut base = vec![mk_doc(0, "https://a.example/", "A"), mk_doc(5, "https://b.example/", "B")];
        let current = vec![
            mk_doc(0, "https://a.example/", "A"),
            mk_doc(5, "https://steam.example/", "Steam"),
            mk_doc(1, "https://other.example/", "Other"),
        ];
        let added = merge_missing_docs(&mut base, &current);
        assert_eq!(added, 2);
        assert_eq!(base.len(), 4);
        assert_eq!(base[2].url, "https://steam.example/");
        assert!(!base.iter().take(2).any(|d| d.id == base[2].id && d.url == base[2].url));
        // No duplicate ids.
        let ids: HashSet<usize> = base.iter().map(|d| d.id).collect();
        assert_eq!(ids.len(), base.len());
        // Existing URL not overwritten.
        assert_eq!(base[0].title, "A");
        // Second merge is a no-op.
        assert_eq!(merge_missing_docs(&mut base, &current), 0);
    }
}
