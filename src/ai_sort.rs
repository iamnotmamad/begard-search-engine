//! AI sorting: after the normal search algorithm returns candidates, send the
//! top 50 results as JSON to the AI model and ask it to return the same result
//! indices ordered by relevance to the user's query. A deterministic lexical
//! fallback keeps the option useful when the model endpoint is unavailable
//! (rate limit, timeout, disabled agent).

use crate::config::AiConfig;
use crate::index::{parse_query, scoring_terms};
use crate::tokenizer::tokenize;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;

/// Maximum number of top results handed to the AI sorter.
pub const AI_SORT_MAX_CANDIDATES: usize = 50;

/// Minimum number of genuinely relevant top results expected before the
/// result-sorting agent considers a result page Google-quality. Searches
/// below this threshold trigger the keyless external search + crawl/index
/// rescue even when the first result is relevant.
pub const QUALITY_MIN_TOP_RESULTS: usize = 5;

/// Deterministic quality judgement for a candidate window. Used both as a
/// fallback when the model is unavailable and as a strict gate alongside the
/// model verdict so below-Google-quality pages always trigger the external
/// search + crawl/index rescue.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QualityReport {
    pub passed: bool,
    pub score: f64,
    pub result_count: usize,
    pub strong_results: usize,
    pub relevant_results: usize,
    pub domains: usize,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SortCandidate {
    /// 1-based original rank/index in the search result window.
    pub index: usize,
    pub title: String,
    pub url: String,
    pub domain: String,
    pub snippet: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SortOut {
    /// Reordered candidate indices (1-based, the same ids sent to the AI).
    pub order: Vec<usize>,
    /// Reordered candidates (full JSON objects in the new order).
    pub results: Vec<SortCandidate>,
    pub used_llm: bool,
    pub took_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// 1-based indices the AI/classifier flagged as unsafe.
    #[serde(default)]
    pub unsafe_order: Vec<usize>,
}

/// Rich response from the AI sorter: a full permutation plus the
/// first-page relevance verdict and an optional external-search query hint.
/// When `page_relevant` is false (or `action` is `external_search`), the
/// caller invokes the server-side `external_web_search` tool (keyless ddgs +
/// crawl/index) and re-runs the local search before showing results.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SortAssessment {
    /// Complete permutation of candidate positions (0-based).
    pub order: Vec<usize>,
    /// Whether the local first-page results genuinely satisfy the query.
    #[serde(default)]
    pub page_relevant: Option<bool>,
    /// Short query the model suggests for the external web-search tool.
    #[serde(default)]
    pub search_query: Option<String>,
    /// Optional short explanation (for logs/debugging).
    #[serde(default)]
    pub reason: Option<String>,
    /// 0-based candidate positions classified as unsafe (pornographic,
    /// immoral or violent). Populated by the configured model and merged with
    /// the deterministic Safe Search classifier; the server tags these
    /// documents as `unsafe` in the index/SQLite and, when Safe Search is on,
    /// removes them from the visible results.
    #[serde(default)]
    pub unsafe_indices: Vec<usize>,
}

/// Deterministic Safe Search classification of candidate previews. Returns
/// 0-based candidate positions the classifier flags as unsafe.
pub fn detect_unsafe_candidates(candidates: &[SortCandidate]) -> Vec<usize> {
    candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            crate::safe_search::classify_parts(
                &c.domain,
                &c.url,
                &c.title,
                "",
                &c.snippet,
            )
            .unsafe_flag
        })
        .map(|(i, _)| i)
        .collect()
}

/// Truncate text by characters and collapse whitespace for compact prompts.
pub fn clean_snippet(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_space = false;
    for ch in s.chars() {
        let c = if ch.is_whitespace() { ' ' } else { ch };
        if c == ' ' {
            if prev_space || out.is_empty() {
                continue;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
        if out.chars().count() >= max_chars {
            break;
        }
        out.push(c);
    }
    out.trim().to_string()
}

pub fn build_sort_messages(query: &str, candidates: &[SortCandidate]) -> (String, String) {
    build_sort_messages_safe(query, candidates, false)
}

/// Build the sorter prompt for a given Safe Search mode. The model is always
/// asked to list unsafe candidates; when `safe_search` is true it is told
/// those candidates will be removed entirely and tagged `unsafe` in the
/// database. The JSON payload sent to the model includes `"safe_search"`.
pub fn build_sort_messages_safe(
    query: &str,
    candidates: &[SortCandidate],
    safe_search: bool,
) -> (String, String) {
    let safe_rule = if safe_search {
        "Safe Search is ON: you MUST list every pornographic, sexually explicit, prostitution/immorality-promoting, gambling/drug-promoting, or graphic violent/gore/execution/terror result in `unsafe_indices` (using each candidate's `index` value). The server removes those candidates from the results and tags them `unsafe` in the database; never place them in the top results, and rank only the remaining safe candidates meaningfully."
    } else {
        "Safe Search is OFF for this user: still list every pornographic, sexually explicit, prostitution/immorality-promoting, gambling/drug-promoting, or graphic violent/gore/execution/terror result in `unsafe_indices` (using each candidate's `index` value) so the server can tag it `unsafe` in the database, but keep all candidates in `order` since the user allowed safe-off results."
    };
    let system = format!(
        "You are Begard AI Sorting, a strict Google-level search quality judge and result re-ranker with one external search tool: \
`external_web_search(query)` — when invoked, the server runs keyless external web search, crawls and indexes the found pages into the local database, then re-runs the local search. \
You receive the user's search query, the Safe Search mode, and a JSON array of the local search results: \
{{\"query\":\"...\",\"safe_search\":true/false,\"results\":[{{\"index\":1,\"title\":\"...\",\"url\":\"...\",\"domain\":\"...\",\"snippet\":\"...\"}},...]}}. \
Judge the local results against a strict Google-level quality bar, especially the first page (top 10) and top 5: \
- The top result and top 3 must directly be about the query subject in their title and/or site identity (domain/brand). Pages that only mention the query word incidentally in body/snippet/footer, or that answer a different meaning of an ambiguous brand/product/topic (for example searching a game launcher but getting unrelated pages), are NOT relevant. \
- Match the intent: download/news/definition/how-to/brand/navigational/comparison. \
- Fewer than 5 genuinely useful results, low-quality/spam/echo pages, or any off-topic top-3 result means the page is below the Google bar. \
{safe_rule} \
Set `page_relevant` to false and `quality_ok` to false whenever the local results are off-topic, only incidental, too few, or would not satisfy a user who expects Google-quality results. \
When results are not relevant or below that bar, invoke the external search tool: return `\"action\":\"external_search\"`, set `\"page_relevant\":false`, `\"quality_ok\":false`, and provide a short `\"search_query\"` for external engines (same language as the user when useful). \
Only if the results are genuinely Google-quality, set `\"page_relevant\":true`, `\"quality_ok\":true`, and do not request external search. \
Rank ALL results by how directly and accurately they answer or satisfy the user's query. \
Consider: exact subject match in title, whether the page is about the query subject vs. only mentioning it, intent, source authority/domain fit, snippet relevance, and freshness when the query asks for news/latest. \
Do NOT translate, invent, drop, or duplicate safe results. \
Return ONLY strict JSON with no markdown or commentary in one of these exact shapes: \
{{\"order\":[1,3,2,...],\"page_relevant\":true,\"quality_ok\":true,\"unsafe_indices\":[]}} \
or \
{{\"action\":\"external_search\",\"search_query\":\"...\",\"page_relevant\":false,\"quality_ok\":false,\"order\":[1,3,2,...],\"unsafe_indices\":[]}} \
where order is a permutation of every given index (most relevant first), and unsafe_indices lists the `index` values of unsafe candidates (empty array when none)."
    );
    let results: Vec<&SortCandidate> = candidates.iter().collect();
    let user = json!({
        "query": query,
        "safe_search": safe_search,
        "count": candidates.len(),
        "results": results,
    })
    .to_string();
    (system, user)
}

fn parse_json_value(content: &str) -> Option<Value> {
    let text = content.trim();
    let text = if let Some(rest) = text.strip_prefix("```") {
        let rest = rest.trim_start_matches("json").trim_start_matches("JSON");
        rest.trim_start_matches('\n').trim_end_matches("```").trim()
    } else {
        text
    };
    let start = text.find(['{', '['])?;
    let end = text.rfind(['}', ']'])?;
    if end < start {
        return None;
    }
    serde_json::from_str(&text[start..=end]).ok()
}

/// Validate that `order` is a complete permutation of `0..n`.
pub fn validate_order(order: &[usize], n: usize) -> bool {
    if order.len() != n {
        return false;
    }
    let mut seen = vec![false; n];
    order.iter().all(|&p| {
        p < n && if seen[p] {
            false
        } else {
            seen[p] = true;
            true
        }
    })
}

/// Extract a complete permutation of candidate positions from a parsed JSON
/// value. Accepts `{"order":[...]}`, other common wrapper keys, a bare array,
/// integer indices, or objects containing an `index`/`rank`/`url`.
fn order_from_value(v: &Value, candidates: &[SortCandidate]) -> Option<Vec<usize>> {
    let n = candidates.len();
    if n == 0 {
        return Some(Vec::new());
    }
    let arr: Option<&Vec<Value>> = if let Some(a) = v.as_array() {
        Some(a)
    } else if let Some(o) = v.as_object() {
        ["order", "ranking", "ranked", "sorted", "results", "indices", "ids", "order_indices"]
            .iter()
            .find_map(|k| o.get(*k).and_then(|x| x.as_array()))
            .or_else(|| {
                o.values()
                    .find(|x| x.is_array())
                    .and_then(|x| x.as_array())
            })
    } else {
        None
    };
    let arr = arr?;
    // Flatten simple tokens (int or object/string) in arrival order so mixed
    // arrays like [{"url": ...}, {"index": 1}] preserve the model's order.
    enum Raw {
        Int(usize),
        Url(String),
    }
    let mut raw: Vec<Raw> = Vec::new();
    for item in arr {
        if let Some(i) = item.as_i64() {
            if i >= 0 {
                raw.push(Raw::Int(i as usize));
            }
        } else if let Some(s) = item.as_str() {
            if let Ok(i) = s.trim().parse::<usize>() {
                raw.push(Raw::Int(i));
            } else if !s.trim().is_empty() {
                raw.push(Raw::Url(s.trim().to_lowercase()));
            }
        } else if let Some(o) = item.as_object() {
            let idx = ["index", "rank", "position", "id"]
                .iter()
                .find_map(|k| o.get(*k).and_then(|x| x.as_u64()))
                .map(|x| x as usize);
            if let Some(i) = idx {
                raw.push(Raw::Int(i));
            }
            if let Some(u) = o.get("url").and_then(|x| x.as_str()) {
                raw.push(Raw::Url(u.trim().to_lowercase()));
            }
        }
    }
    // Map to candidate positions. Candidate.index is 1-based; tolerate a
    // zero-based array when the model returns 0..n-1 instead of 1..n.
    let zero_based = raw.iter().any(|r| matches!(r, Raw::Int(0)));
    let mut positions: Vec<usize> = Vec::new();
    let mut seen = vec![false; n];
    for item in raw {
        let pos = match item {
            Raw::Int(v) if zero_based => v,
            Raw::Int(v) => candidates
                .iter()
                .position(|c| c.index == v)
                .unwrap_or(usize::MAX),
            Raw::Url(url) => candidates
                .iter()
                .position(|c| c.url.trim().to_lowercase() == url)
                .unwrap_or(usize::MAX),
        };
        if pos < n && !seen[pos] {
            seen[pos] = true;
            positions.push(pos);
        }
    }
    if positions.is_empty() && !arr.is_empty() {
        return None;
    }
    for pos in 0..n {
        if !seen[pos] {
            positions.push(pos);
        }
    }
    positions.truncate(n);
    Some(positions)
}

/// Parse the model's JSON response into a complete permutation of candidate
/// positions (`0..candidates.len()`). Accepts `{"order":[...]}`, other common
/// wrapper keys, a bare array, integer indices, or objects containing an
/// `index`/`rank`/`url`. Missing results are appended in original order so the
/// output is always a full permutation.
pub fn parse_order(content: &str, candidates: &[SortCandidate]) -> Option<Vec<usize>> {
    let n = candidates.len();
    if n == 0 {
        return Some(Vec::new());
    }
    let v = parse_json_value(content)?;
    order_from_value(&v, candidates)
}

fn take_query_string(o: &serde_json::Map<String, Value>) -> Option<String> {
    let raw = ["search_query", "external_query", "web_query", "query"]
        .iter()
        .find_map(|k| o.get(*k).and_then(|x| x.as_str()))?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if raw.is_empty() {
        return None;
    }
    Some(raw.chars().take(120).collect())
}

/// Extract unsafe candidate positions from the model's JSON response.
/// Accepts an array of 1-based candidate `index` values (as requested in the
/// prompt), zero-based positions when 0 is present, URL strings, or objects
/// with an `index`/`url`. Returns sorted, deduplicated 0-based positions.
fn parse_unsafe_indices(v: &Value, candidates: &[SortCandidate]) -> Vec<usize> {
    let Some(o) = v.as_object() else {
        return Vec::new();
    };
    let arr = [
        "unsafe_indices",
        "unsafe_results",
        "unsafe",
        "blocked_indices",
        "nsfw_indices",
        "adult_indices",
    ]
    .iter()
    .find_map(|k| o.get(*k).and_then(|x| x.as_array()));
    let Some(arr) = arr else {
        return Vec::new();
    };
    let has_zero = arr.iter().any(|x| x.as_i64() == Some(0));
    let map_index = |i: usize| -> Option<usize> {
        if has_zero {
            Some(i)
        } else {
            candidates.iter().position(|c| c.index == i)
        }
    };
    let mut positions: Vec<usize> = Vec::new();
    for item in arr {
        let pos = if let Some(i) = item.as_i64() {
            if i < 0 {
                None
            } else {
                map_index(i as usize)
            }
        } else if let Some(s) = item.as_str() {
            let t = s.trim();
            t.parse::<usize>()
                .ok()
                .and_then(map_index)
                .or_else(|| {
                    candidates
                        .iter()
                        .position(|c| c.url.trim().to_lowercase() == t.to_lowercase())
                })
        } else if let Some(oo) = item.as_object() {
            ["index", "rank", "position", "id"]
                .iter()
                .find_map(|k| oo.get(*k).and_then(|x| x.as_u64()))
                .map(|i| map_index(i as usize))
                .flatten()
                .or_else(|| {
                    oo.get("url").and_then(|x| x.as_str()).and_then(|u| {
                        candidates.iter().position(|c| {
                            c.url.trim().to_lowercase() == u.trim().to_lowercase()
                        })
                    })
                })
        } else {
            None
        };
        if let Some(p) = pos {
            if p < candidates.len() && !positions.contains(&p) {
                positions.push(p);
            }
        }
    }
    positions.sort();
    positions
}

/// Parse the sorter's richer JSON response: order permutation plus first-page
/// relevance verdict and optional external-search query. Backward compatible:
/// a plain `{"order":[...]}` has `page_relevant: None` (the caller then uses
/// the deterministic heuristic). Supports the explicit tool action shape
/// `{"action":"external_search","search_query":"...","page_relevant":false}`
/// even when `order` is omitted (identity order is used as fallback).
pub fn parse_assessment(content: &str, candidates: &[SortCandidate]) -> Option<SortAssessment> {
    let v = parse_json_value(content)?;
    let obj = v.as_object();
    let mut external_action = false;
    if let Some(o) = obj {
        for key in ["action", "tool", "name", "type"] {
            if let Some(a) = o.get(key).and_then(|x| x.as_str()) {
                let l = a.to_ascii_lowercase();
                if l.contains("external")
                    || l.contains("web_search")
                    || l.contains("search_web")
                    || l.contains("rescue")
                    || l.contains("discover")
                {
                    external_action = true;
                }
            }
        }
        for key in [
            "use_external_search",
            "needs_external_search",
            "needs_web_search",
            "external_search",
            "web_search",
            "search_external",
        ] {
            if o.get(key).and_then(|x| x.as_bool()) == Some(true) {
                external_action = true;
            }
        }
    }
    let mut page_relevant: Option<bool> = None;
    if let Some(o) = obj {
        for key in ["page_relevant", "results_relevant", "relevant", "first_page_relevant", "sufficient"] {
            if let Some(b) = o.get(key).and_then(|x| x.as_bool()) {
                page_relevant = Some(b);
                break;
            }
        }
        if page_relevant.is_none() {
            for key in ["needs_external_search", "use_external_search", "needs_web_search"] {
                if let Some(b) = o.get(key).and_then(|x| x.as_bool()) {
                    page_relevant = Some(!b);
                    break;
                }
            }
        }
        // Strict Google-level quality verdict: a `quality_ok: false` overrides
        // an optimistic relevance flag and forces the external rescue path.
        for key in [
            "quality_ok",
            "quality_pass",
            "passes_quality",
            "meets_quality",
            "meets_quality_bar",
            "google_quality",
            "google_level",
        ] {
            if let Some(b) = o.get(key).and_then(|x| x.as_bool()) {
                if !b {
                    page_relevant = Some(false);
                } else if page_relevant.is_none() {
                    page_relevant = Some(true);
                }
                break;
            }
        }
        if external_action {
            page_relevant = Some(false);
        }
    }
    // Some providers nest tool arguments as {"arguments": {"query": ...}}.
    let search_query = obj.and_then(|o| {
        take_query_string(o).or_else(|| {
            let arg = o.get("arguments")?;
            let arg_obj = if let Some(ao) = arg.as_object() {
                Some(ao.clone())
            } else {
                arg.as_str()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .and_then(|v| v.as_object().cloned())
            }?;
            take_query_string(&arg_obj)
        })
    });
    let reason = obj
        .and_then(|o| {
            ["reason", "explanation", "why"]
                .iter()
                .find_map(|k| o.get(*k).and_then(|x| x.as_str()))
        })
        .map(|r| r.trim().chars().take(240).collect::<String>())
        .filter(|r| !r.is_empty());
    let order = match order_from_value(&v, candidates) {
        Some(o) => o,
        None if external_action || page_relevant == Some(false) => (0..candidates.len()).collect(),
        None => return None,
    };
    let unsafe_indices = parse_unsafe_indices(&v, candidates);
    Some(SortAssessment {
        order,
        page_relevant,
        search_query,
        reason,
        unsafe_indices,
    })
}

fn lower_tokens(s: &str) -> Vec<String> {
    tokenize(s)
        .into_iter()
        .map(|t| t.to_lowercase())
        .filter(|t| t.chars().count() >= 2)
        .collect()
}

fn count_occurrences(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    haystack.matches(needle).count()
}

/// Deterministic fallback sorter used when the LLM endpoint is unavailable.
/// Scores each candidate by query-term presence in title/domain/snippet with
/// a small original-rank tie-break, keeping a full permutation.
pub fn heuristic_order(query: &str, candidates: &[SortCandidate]) -> Vec<usize> {
    let n = candidates.len();
    if n <= 1 {
        return (0..n).collect();
    }
    let q_clean = query.trim().to_lowercase();
    let q_tokens = lower_tokens(query);
    let mut scored: Vec<(f64, usize)> = candidates
        .iter()
        .enumerate()
        .map(|(pos, c)| {
            let title = c.title.to_lowercase();
            let domain = c.domain.trim_start_matches("www.").to_lowercase();
            let snippet = c.snippet.to_lowercase();
            let mut score = 0.0;
            if !q_clean.is_empty() {
                if title == q_clean {
                    score += 18.0;
                } else if title.contains(&q_clean) {
                    score += 10.0;
                }
                if c.url.to_lowercase().contains(&q_clean.replace(' ', "-")) {
                    score += 6.0;
                }
                if domain.split('.').next() == Some(q_clean.as_str()) {
                    score += 8.0;
                }
            }
            for tok in &q_tokens {
                if title.contains(tok) {
                    score += 5.0;
                }
                if domain.contains(tok) {
                    score += 3.5;
                }
                let body_hits = count_occurrences(&snippet, tok).min(3) as f64;
                score += body_hits * 1.1;
                if title.split(|ch: char| !ch.is_alphanumeric() && !('\u{0600}'..='\u{06FF}').contains(&ch)).any(|w| w == tok) {
                    score += 1.5;
                }
            }
            // Tiny original-rank tie-break so stable ordering is preserved.
            score += (n - pos) as f64 * 0.001;
            (score, pos)
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });
    scored.into_iter().map(|(_, pos)| pos).collect()
}

/// Deterministic relevance check used when the model omits `page_relevant`
/// or is unavailable: the top results must match at least one subject token
/// in title or domain (single-term queries), or cover half the subject tokens
/// in title/domain (multi-term queries), with a softer fallback for 3+ top
/// results that at least mention the subject tokens.
pub fn heuristic_relevance(query: &str, candidates: &[SortCandidate]) -> bool {
    if candidates.is_empty() {
        return false;
    }
    let mut q_tokens: Vec<String> = scoring_terms(&parse_query(query))
        .into_iter()
        .map(|t| t.to_lowercase())
        .filter(|t| t.chars().count() >= 2)
        .collect();
    if q_tokens.is_empty() {
        q_tokens = lower_tokens(query);
    }
    q_tokens.sort();
    q_tokens.dedup();
    if q_tokens.is_empty() {
        return true;
    }
    let q_clean = query.trim().to_lowercase();
    let top = &candidates[..candidates.len().min(10)];
    let single = q_tokens.len() == 1;
    let needed = if single { 1 } else { (q_tokens.len() + 1) / 2 };
    let mut strong = 0usize;
    let mut soft = 0usize;
    for c in top {
        let title = c.title.to_lowercase();
        // The leading title segment is the page's own subject; a query word
        // that only shows up in a long tail like "AIRem - Free games (Steam)"
        // is an incidental mention, not subject relevance for single-term
        // navigational/brand queries.
        let title_main = title
            .split(['|', '—', '–'])
            .next()
            .unwrap_or("")
            .split(" - ")
            .next()
            .unwrap_or("")
            .trim();
        let domain = c.domain.trim_start_matches("www.").to_lowercase();
        let url = c.url.to_lowercase();
        let snippet = c.snippet.to_lowercase();
        if !q_clean.is_empty() {
            let hit = if single {
                title_main.contains(&q_clean)
            } else {
                title.contains(&q_clean)
            };
            if hit {
                return true;
            }
        }
        let mut title_hits = 0usize;
        let mut domain_hits = 0usize;
        let mut any_hits = 0usize;
        for tok in &q_tokens {
            let t = if single {
                title_main.contains(tok.as_str())
            } else {
                title.contains(tok.as_str())
            };
            let d = domain.contains(tok.as_str());
            let u = url.contains(tok.as_str());
            let s = snippet.contains(tok.as_str());
            if t {
                title_hits += 1;
            }
            if d || u {
                domain_hits += 1;
            }
            if t || d || u || s {
                any_hits += 1;
            }
        }
        if title_hits >= needed || (domain_hits >= needed && (title_hits >= 1 || single)) {
            strong += 1;
        }
        if any_hits >= needed {
            soft += 1;
        }
    }
    strong >= 1 || (!single && soft >= 3)
}

/// Deterministic subject-match pair `(strong, relevant)` for one candidate.
/// Strong means the query subject is in the page's own title lead or site
/// identity (domain/url); relevant also allows snippet/body mention coverage.
fn subject_match(
    q_tokens: &[String],
    single: bool,
    q_clean: &str,
    c: &SortCandidate,
) -> (bool, bool) {
    let title = c.title.to_lowercase();
    let title_main = title
        .split(['|', '—', '–'])
        .next()
        .unwrap_or("")
        .split(" - ")
        .next()
        .unwrap_or("")
        .trim();
    let domain = c.domain.trim_start_matches("www.").to_lowercase();
    let url = c.url.to_lowercase();
    let snippet = c.snippet.to_lowercase();
    if !q_clean.is_empty() {
        let hit = if single {
            title_main.contains(q_clean)
                || domain.split('.').next() == Some(q_clean)
                || domain.contains(q_clean)
        } else {
            title.contains(q_clean)
                || domain.contains(q_clean)
                || url.contains(&q_clean.replace(' ', "-"))
        };
        if hit {
            return (true, true);
        }
    }
    let needed = if single { 1 } else { (q_tokens.len() + 1) / 2 };
    let mut title_hits = 0usize;
    let mut domain_hits = 0usize;
    let mut any_hits = 0usize;
    for tok in q_tokens {
        let t = if single {
            title_main.contains(tok.as_str())
        } else {
            title.contains(tok.as_str())
        };
        let d = domain.contains(tok.as_str());
        let u = url.contains(tok.as_str());
        let s = snippet.contains(tok.as_str());
        if t {
            title_hits += 1;
        }
        if d || u {
            domain_hits += 1;
        }
        if t || d || u || s {
            any_hits += 1;
        }
    }
    let strong =
        title_hits >= needed || (domain_hits >= needed && (title_hits >= 1 || single));
    let relevant = any_hits >= needed;
    (strong, relevant)
}

/// Strict deterministic Google-level quality gate. Unlike `heuristic_relevance`
/// (which only answers "is anything on point?"), this requires enough results,
/// subject coverage in titles/site identity, a relevant top result and a
/// quality score above the bar. Callers trigger the external search rescue
/// whenever `passed` is false.
pub fn heuristic_quality(
    query: &str,
    candidates: &[SortCandidate],
    min_results: usize,
) -> QualityReport {
    let count = candidates.len();
    let mut q_tokens: Vec<String> = scoring_terms(&parse_query(query))
        .into_iter()
        .map(|t| t.to_lowercase())
        .filter(|t| t.chars().count() >= 2)
        .collect();
    if q_tokens.is_empty() {
        q_tokens = lower_tokens(query);
    }
    q_tokens.sort();
    q_tokens.dedup();
    let domains: HashSet<String> = candidates
        .iter()
        .map(|c| c.domain.trim_start_matches("www.").to_lowercase())
        .collect();
    if q_tokens.is_empty() {
        let passed = count > 0 && (min_results == 0 || count >= min_results);
        return QualityReport {
            passed,
            score: if passed { 1.0 } else { 0.0 },
            result_count: count,
            strong_results: count,
            relevant_results: count,
            domains: domains.len(),
            issues: if passed {
                Vec::new()
            } else {
                vec!["empty_result_page".into()]
            },
        };
    }
    if count == 0 {
        return QualityReport {
            passed: false,
            score: 0.0,
            result_count: 0,
            strong_results: 0,
            relevant_results: 0,
            domains: 0,
            issues: vec!["empty_result_page".into()],
        };
    }
    let q_clean = query.trim().to_lowercase();
    let single = q_tokens.len() == 1;
    let top = &candidates[..count.min(10)];
    let mut pairs: Vec<(bool, bool)> = Vec::with_capacity(top.len());
    let mut strong_results = 0usize;
    let mut relevant_results = 0usize;
    let mut top3_strong = 0usize;
    let mut top1_strong = false;
    for (i, c) in top.iter().enumerate() {
        let (strong, relevant) = subject_match(&q_tokens, single, &q_clean, c);
        pairs.push((strong, relevant));
        if strong {
            strong_results += 1;
            if i < 3 {
                top3_strong += 1;
            }
        }
        if relevant {
            relevant_results += 1;
        }
        if i == 0 {
            top1_strong = strong;
        }
    }
    let top1_relevant = pairs.first().map(|p| p.1).unwrap_or(false);
    let top5_n = top.len().min(5);
    let top5_relevant = pairs.iter().take(5).filter(|p| p.1).count();
    let mut issues = Vec::new();
    let count_ok = min_results == 0 || count >= min_results;
    if !count_ok {
        issues.push(format!("low_result_count:{count}/{min_results}"));
    }
    let strong_ok = if single {
        top3_strong >= 1 && top1_relevant
    } else {
        top3_strong >= 1 && relevant_results >= 2 && top5_relevant >= 2
    };
    if !strong_ok {
        issues.push(format!(
            "weak_subject_coverage:strong={strong_results},relevant={relevant_results},top3_strong={top3_strong}"
        ));
    }
    if !top1_relevant {
        issues.push("top1_not_relevant".into());
    }
    let mut score = 0.0;
    score += 0.40 * (top5_relevant.min(top5_n) as f64 / top5_n.max(1) as f64);
    score += 0.25 * (strong_results.min(3) as f64 / 3.0);
    score += 0.20 * if top1_relevant { 1.0 } else { 0.0 };
    score += 0.15 * (domains.len().min(3) as f64 / 3.0);
    if single && !top1_strong {
        score *= 0.7;
    }
    if !count_ok {
        score *= 0.7;
    }
    let score = (score * 1000.0).round() / 1000.0;
    let score_ok = score >= 0.45;
    if !score_ok {
        issues.push(format!("quality_score_below_bar:{score:.2}"));
    }
    let passed = count_ok && strong_ok && top1_relevant && score_ok;
    QualityReport {
        passed,
        score,
        result_count: count,
        strong_results,
        relevant_results,
        domains: domains.len(),
        issues,
    }
}

/// Complete deterministic assessment used when the LLM sorter is disabled or
/// unavailable: heuristic ordering plus semantic first-page relevance. The
/// caller also runs `heuristic_quality` as a strict gate.
pub fn heuristic_assessment(query: &str, candidates: &[SortCandidate]) -> SortAssessment {
    heuristic_assessment_safe(query, candidates, false)
}

/// Deterministic assessment with Safe Search classification merged in. The
/// `safe_search` flag is accepted for symmetry with the LLM path; callers
/// filter `unsafe_indices` out of the visible results when Safe Search is on.
pub fn heuristic_assessment_safe(
    query: &str,
    candidates: &[SortCandidate],
    _safe_search: bool,
) -> SortAssessment {
    SortAssessment {
        order: heuristic_order(query, candidates),
        page_relevant: Some(heuristic_relevance(query, candidates)),
        search_query: None,
        reason: None,
        unsafe_indices: detect_unsafe_candidates(candidates),
    }
}

async fn request_sorter_content(
    config: &AiConfig,
    query: &str,
    candidates: &[SortCandidate],
    timeout_secs: u64,
    safe_search: bool,
) -> Result<String, String> {
    if !config.enabled {
        return Err("search agent disabled; start serve with --search-agent".into());
    }
    if config.api_type != "openai" {
        return Err(format!("unsupported ai api_type: {}", config.api_type));
    }
    let (system, user) = build_sort_messages_safe(query, candidates, safe_search);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs.clamp(3, 120)))
        .connect_timeout(std::time::Duration::from_secs(5))
        .user_agent("BegardAISort/1.0")
        .build()
        .map_err(|e| format!("ai sort client error: {e}"))?;
    let mut req = client.post(config.chat_completions_url()).json(&json!({
        "model": config.model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ],
        "temperature": 0.1,
        "stream": false
    }));
    if !config.api_key.is_empty() {
        req = req.bearer_auth(&config.api_key);
    }
    if !config.provider.is_empty() {
        req = req.header("X-Provider", &config.provider);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("ai sort request failed: {e}"))?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let snippet: String = body.chars().take(220).collect();
        return Err(format!("ai sort HTTP {}: {}", status.as_u16(), snippet));
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| format!("ai sort invalid JSON: {e}"))?;
    let content = v
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .ok_or_else(|| "ai sort response missing choices[0].message.content".to_string())?;
    Ok(content.to_string())
}

/// Ask the model to sort candidates AND judge whether the first-page local
/// results are relevant (returning an external-search query hint if not).
pub async fn assess_with_llm(
    config: &AiConfig,
    query: &str,
    candidates: &[SortCandidate],
    timeout_secs: u64,
) -> Result<SortAssessment, String> {
    assess_with_llm_safe(config, query, candidates, timeout_secs, false).await
}

/// LLM assessment with Safe Search awareness. The deterministic classifier is
/// always merged into `unsafe_indices` so unsafe pages are tagged even when
/// the model overlooks them.
pub async fn assess_with_llm_safe(
    config: &AiConfig,
    query: &str,
    candidates: &[SortCandidate],
    timeout_secs: u64,
    safe_search: bool,
) -> Result<SortAssessment, String> {
    if candidates.is_empty() {
        return Ok(SortAssessment {
            order: Vec::new(),
            page_relevant: Some(false),
            search_query: None,
            reason: None,
            unsafe_indices: Vec::new(),
        });
    }
    let content =
        request_sorter_content(config, query, candidates, timeout_secs, safe_search).await?;
    let mut a = parse_assessment(&content, candidates)
        .ok_or_else(|| "ai sort response could not be parsed as an order".to_string())?;
    for p in detect_unsafe_candidates(candidates) {
        if !a.unsafe_indices.contains(&p) {
            a.unsafe_indices.push(p);
        }
    }
    a.unsafe_indices.sort();
    Ok(a)
}

/// Ask the configured OpenAI-compatible model to sort the candidates.
/// Returns a complete permutation of positions.
pub async fn sort_with_llm(
    config: &AiConfig,
    query: &str,
    candidates: &[SortCandidate],
    timeout_secs: u64,
) -> Result<Vec<usize>, String> {
    if candidates.len() <= 1 {
        return Ok((0..candidates.len()).collect());
    }
    assess_with_llm(config, query, candidates, timeout_secs)
        .await
        .map(|a| a.order)
}

/// Run LLM sorting with graceful fallback to the deterministic lexical sorter.
pub async fn sort_candidates(
    config: &AiConfig,
    query: &str,
    candidates: &[SortCandidate],
    timeout_secs: u64,
) -> (Vec<usize>, bool, Option<String>) {
    if candidates.len() <= 1 {
        return ((0..candidates.len()).collect(), false, None);
    }
    match sort_with_llm(config, query, candidates, timeout_secs).await {
        Ok(order) => (order, true, None),
        Err(err) => (heuristic_order(query, candidates), false, Some(err)),
    }
}

/// Run LLM sorting + relevance assessment with graceful fallback. The
/// fallback produces heuristic ordering and a deterministic relevance verdict
/// so the external-search rescue flow still works when the model is down.
pub async fn assess_candidates(
    config: &AiConfig,
    query: &str,
    candidates: &[SortCandidate],
    timeout_secs: u64,
) -> (SortAssessment, bool, Option<String>) {
    assess_candidates_safe(config, query, candidates, timeout_secs, false).await
}

/// Assess + sort candidates with Safe Search awareness (see
/// [`assess_with_llm_safe`]). Falls back to the deterministic assessment with
/// classifier-derived unsafe indices.
pub async fn assess_candidates_safe(
    config: &AiConfig,
    query: &str,
    candidates: &[SortCandidate],
    timeout_secs: u64,
    safe_search: bool,
) -> (SortAssessment, bool, Option<String>) {
    if candidates.is_empty() {
        return (
            SortAssessment {
                order: Vec::new(),
                page_relevant: Some(false),
                search_query: None,
                reason: None,
                unsafe_indices: Vec::new(),
            },
            false,
            None,
        );
    }
    match assess_with_llm_safe(config, query, candidates, timeout_secs, safe_search).await {
        Ok(a) => (a, true, None),
        Err(err) => {
            let assessment = heuristic_assessment_safe(query, candidates, safe_search);
            (assessment, false, Some(err))
        }
    }
}

/// Reorder items by a permutation, dropping any positions listed in
/// `exclude`. Missing non-excluded items are appended in original order;
/// excluded items never appear in the output.
pub fn apply_order_excluding<T>(items: Vec<T>, order: &[usize], exclude: &[usize]) -> Vec<T> {
    let n = items.len();
    let mut slots: Vec<Option<T>> = items.into_iter().map(Some).collect();
    let mut out: Vec<T> = Vec::with_capacity(n);
    let mut used = vec![false; n];
    for &pos in order {
        if pos < n && !used[pos] && !exclude.contains(&pos) {
            if let Some(item) = slots[pos].take() {
                used[pos] = true;
                out.push(item);
            }
        }
    }
    for (pos, slot) in slots.into_iter().enumerate() {
        if !used[pos] && !exclude.contains(&pos) {
            if let Some(item) = slot {
                out.push(item);
            }
        }
    }
    out
}

/// Reorder items by a permutation of positions. Invalid/duplicate positions
/// are ignored; any missing items are appended in original order.
pub fn apply_order<T>(items: Vec<T>, order: &[usize]) -> Vec<T> {
    let n = items.len();
    if n <= 1 {
        return items;
    }
    let mut slots: Vec<Option<T>> = items.into_iter().map(Some).collect();
    let mut out: Vec<T> = Vec::with_capacity(n);
    let mut used = vec![false; n];
    for &pos in order {
        if pos < n && !used[pos] {
            if let Some(item) = slots[pos].take() {
                used[pos] = true;
                out.push(item);
            }
        }
    }
    for (pos, slot) in slots.into_iter().enumerate() {
        if !used[pos] {
            if let Some(item) = slot {
                out.push(item);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cands() -> Vec<SortCandidate> {
        vec![
            SortCandidate {
                index: 1,
                title: "آموزش پایتون برای مبتدیان".into(),
                url: "https://a.ir/python".into(),
                domain: "a.ir".into(),
                snippet: "مقدمه‌ای بر زبان پایتون".into(),
            },
            SortCandidate {
                index: 2,
                title: "دانلود بازی اندروید".into(),
                url: "https://b.ir/game".into(),
                domain: "b.ir".into(),
                snippet: "بازی جدید برای گوشی".into(),
            },
            SortCandidate {
                index: 3,
                title: "Python official docs".into(),
                url: "https://python.org".into(),
                domain: "python.org".into(),
                snippet: "Python documentation and tutorial".into(),
            },
        ]
    }

    #[test]
    fn parses_order_object_and_bare_array() {
        let c = cands();
        assert_eq!(parse_order(r#"{"order":[2,1,3]}"#, &c), Some(vec![1, 0, 2]));
        assert_eq!(parse_order("```json\n[3,2,1]\n```", &c), Some(vec![2, 1, 0]));
    }

    #[test]
    fn parses_objects_urls_zero_based_and_fills_missing() {
        let c = cands();
        assert_eq!(
            parse_order(r#"{"results":[{"url":"https://b.ir/game"},{"index":1}]}"#, &c),
            Some(vec![1, 0, 2])
        );
        // Zero-based array [2,0,1] is accepted and missing entries appended.
        assert_eq!(parse_order("[2,0]", &c), Some(vec![2, 0, 1]));
        assert!(parse_order("not json", &c).is_none());
        assert!(parse_order("{}", &c).is_none());
    }

    #[test]
    fn heuristic_prefers_title_subject_over_unrelated() {
        let c = cands();
        let order = heuristic_order("پایتون", &c);
        assert_eq!(order[0], 0);
        let order_en = heuristic_order("python docs", &c);
        assert_eq!(order_en[0], 2);
    }

    #[test]
    fn apply_order_handles_duplicates_and_missing() {
        let items = vec!["a", "b", "c"];
        assert_eq!(apply_order(items.clone(), &[2, 0, 2]), vec!["c", "a", "b"]);
        assert_eq!(apply_order(items, &[1, 99]), vec!["b", "a", "c"]);
    }

    #[test]
    fn build_messages_contains_json_query_and_results() {
        let c = cands();
        let (sys, user) = build_sort_messages("پایتون", &c);
        assert!(sys.contains("\"order\""));
        assert!(sys.contains("external_web_search"));
        let v: Value = serde_json::from_str(&user).unwrap();
        assert_eq!(v["query"], "پایتون");
        assert_eq!(v["results"].as_array().unwrap().len(), 3);
        assert_eq!(v["results"][0]["index"], 1);
    }

    #[test]
    fn parses_relevance_verdict_and_external_search_tool_call() {
        let c = cands();
        let ok = parse_assessment(r#"{"order":[2,1,3],"page_relevant":true}"#, &c).unwrap();
        assert_eq!(ok.order, vec![1, 0, 2]);
        assert_eq!(ok.page_relevant, Some(true));
        assert!(ok.search_query.is_none());

        let bad = parse_assessment(
            r#"{"order":[1,2,3],"page_relevant":false,"search_query":"steam launcher","reason":"off-topic"}"#,
            &c,
        )
        .unwrap();
        assert_eq!(bad.order, vec![0, 1, 2]);
        assert_eq!(bad.page_relevant, Some(false));
        assert_eq!(bad.search_query.as_deref(), Some("steam launcher"));
        assert_eq!(bad.reason.as_deref(), Some("off-topic"));

        // Tool-action shape without order -> identity fallback order.
        let tool = parse_assessment(
            r#"{"action":"external_search","search_query":"steam game launcher"}"#,
            &c,
        )
        .unwrap();
        assert_eq!(tool.order, vec![0, 1, 2]);
        assert_eq!(tool.page_relevant, Some(false));
        assert_eq!(tool.search_query.as_deref(), Some("steam game launcher"));

        // Missing relevance stays None so the caller can run its heuristic.
        let plain = parse_assessment(r#"{"order":[3,2,1]}"#, &c).unwrap();
        assert_eq!(plain.page_relevant, None);
        assert!(parse_assessment("{}", &c).is_none());
        assert!(validate_order(&[0, 2, 1], 3));
        assert!(!validate_order(&[0, 0, 1], 3));
    }

    #[test]
    fn heuristic_relevance_flags_offtopic_steam_results() {
        let unrelated = vec![
            SortCandidate {
                index: 1,
                title: "دانلود بازی اندروید".into(),
                url: "https://game.ir/android".into(),
                domain: "game.ir".into(),
                snippet: "بهترین بازی‌های موبایل؛ استیم هم بازی دارد".into(),
            },
            SortCandidate {
                index: 2,
                title: "بررسی لپ‌تاپ‌های گیمینگ".into(),
                url: "https://tech.ir/laptop".into(),
                domain: "tech.ir".into(),
                snippet: "برای اجرای بازی‌های سنگین".into(),
            },
        ];
        assert!(!heuristic_relevance("steam", &unrelated));
        // Real live failure: incidental mention of Steam in a long tail.
        let incidental = vec![SortCandidate {
            index: 1,
            title: "AIRem - Free download pc games Linux/Windows/MacOS (Steam, Itch.io) and also HTML5 online games".into(),
            url: "https://airem.pl/".into(),
            domain: "airem.pl".into(),
            snippet: "Play with Me (press-kit, Steam, Itch.io)".into(),
        }];
        assert!(!heuristic_relevance("steam", &incidental));
        let relevant = vec![SortCandidate {
            index: 1,
            title: "Steam — بازی‌های رایانه‌ای".into(),
            url: "https://store.steampowered.com/".into(),
            domain: "store.steampowered.com".into(),
            snippet: "پلتفرم توزیع بازی Steam".into(),
        }];
        assert!(heuristic_relevance("steam", &relevant));
        assert!(heuristic_relevance("پایتون", &cands()));
        assert!(!heuristic_relevance("پایتون", &unrelated));
    }

    #[test]
    fn quality_gate_requires_minimum_count_and_strong_subject() {
        let c = cands();
        // Only 3 candidates: below the Google-quality minimum of 5.
        let low = heuristic_quality("پایتون", &c, 5);
        assert!(!low.passed);
        assert!(low.issues.iter().any(|i| i.contains("low_result_count")));
        // Without the count requirement the obvious python results pass.
        let ok = heuristic_quality("پایتون", &c, 0);
        assert!(ok.passed, "{:?}", ok.issues);
        // Incidental single mention in a long tail is below the bar.
        let weak = vec![SortCandidate {
            index: 1,
            title: "AIRem - Free download pc games Linux/Windows/MacOS (Steam, Itch.io)".into(),
            url: "https://airem.pl/".into(),
            domain: "airem.pl".into(),
            snippet: "Play with Me (press-kit, Steam, Itch.io)".into(),
        }];
        let weak_q = heuristic_quality("steam", &weak, 0);
        assert!(!weak_q.passed, "{:?}", weak_q.issues);
        // Five strong distinct-domain results pass the strict gate.
        let strong: Vec<SortCandidate> = (0..5)
            .map(|i| SortCandidate {
                index: i + 1,
                title: format!("آموزش پایتون بخش {}", i + 1),
                url: format!("https://p{}.ir/python", i + 1),
                domain: format!("p{}.ir", i + 1),
                snippet: "پایتون یک زبان برنامه‌نویسی است".into(),
            })
            .collect();
        let good = heuristic_quality("پایتون", &strong, 5);
        assert!(good.passed, "{:?}", good.issues);
        assert!(good.score >= 0.45);
        let assessment = heuristic_assessment("پایتون", &c);
        assert_eq!(assessment.order.len(), c.len());
        assert_eq!(assessment.page_relevant, Some(true));
    }

    #[test]
    fn quality_ok_false_overrides_optimistic_relevance() {
        let c = cands();
        let a = parse_assessment(
            r#"{"order":[1,2,3],"page_relevant":true,"quality_ok":false,"search_query":"python"}"#,
            &c,
        )
        .unwrap();
        assert_eq!(a.page_relevant, Some(false));
        assert_eq!(a.search_query.as_deref(), Some("python"));
        let b = parse_assessment(r#"{"order":[1,2,3],"quality_ok":true}"#, &c).unwrap();
        assert_eq!(b.page_relevant, Some(true));
    }

    #[test]
    fn safe_search_parses_unsafe_indices_and_excludes_them() {
        let mut c = cands();
        c[1].title = "فیلم سکس خارجی".into();
        c[1].snippet = "پورنوگرافی".into();
        let v: Value = serde_json::from_str(
            r#"{"order":[1,2,3],"page_relevant":true,"quality_ok":true,"unsafe_indices":[2]}"#,
        )
        .unwrap();
        let positions = parse_unsafe_indices(&v, &c);
        assert_eq!(positions, vec![1]);
        let a = parse_assessment(r#"{"order":[2,1,3],"unsafe_indices":[2,3]}"#, &c).unwrap();
        assert_eq!(a.order, vec![1, 0, 2]);
        assert_eq!(a.unsafe_indices, vec![1, 2]);
        // URL and object forms are also understood; zero-based array is accepted.
        let by_url = parse_assessment(
            r#"{"order":[1,2,3],"unsafe_indices":["https://b.ir/game"]}"#,
            &c,
        )
        .unwrap();
        assert_eq!(by_url.unsafe_indices, vec![1]);
        let zero = parse_assessment(r#"{"order":[1,2,3],"unsafe_indices":[0]}"#, &c).unwrap();
        assert_eq!(zero.unsafe_indices, vec![0]);
        // Deterministic detector flags the unsafe candidate; heuristic
        // assessment always includes classifier-unsafe positions.
        assert_eq!(detect_unsafe_candidates(&c), vec![1]);
        let h = heuristic_assessment_safe("فیلم", &c, true);
        assert!(h.unsafe_indices.contains(&1));
        // Excluding the unsafe position removes it from the visible ordering.
        let items = vec!["a", "b", "c"];
        assert_eq!(apply_order_excluding(items, &[0, 1, 2], &[1]), vec!["a", "c"]);
        assert_eq!(
            apply_order_excluding(vec!["a", "b"], &[1, 0], &[0, 1]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn safe_prompt_carries_safe_search_flag_and_rule() {
        let c = cands();
        let (sys, user) = build_sort_messages_safe("پایتون", &c, true);
        assert!(sys.contains("Safe Search is ON"));
        assert!(sys.contains("unsafe_indices"));
        let v: Value = serde_json::from_str(&user).unwrap();
        assert_eq!(v["safe_search"], true);
        let (_, user_off) = build_sort_messages_safe("پایتون", &c, false);
        let v_off: Value = serde_json::from_str(&user_off).unwrap();
        assert_eq!(v_off["safe_search"], false);
    }
}
