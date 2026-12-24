//! Live feedback on search results: "Were you satisfied with the results?"
//!
//! Users can like or dislike the displayed results on the results page. Votes
//! are appended to a per-data-directory CSV user log (`live_feedback.csv`).
//! A dislike additionally logs the displayed result snapshot with the vote and
//! triggers the server-side feedback pipeline: the keyless `ddgs` external
//! search fetches the top 20 results, adds them to the crawler database
//! (`crawl_queue`, source `live-feedback`), indexes fresh pages and asks the AI
//! sorting agent to improve the ordering before the page refreshes once.
//!
//! This module holds only pure logic (CSV escaping/parsing, timestamps, result
//! sanitization, external-query cleanup) so it can be unit-tested without a
//! running server or network.

use crate::crawler;
use crate::search_rescue;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

/// CSV file name inside the data directory (`<data>/live_feedback.csv`).
pub const FEEDBACK_FILE: &str = "live_feedback.csv";

/// Header of the append-only user feedback log. `results` is a JSON array
/// only for `dislike` votes (likes log just the vote/query metadata).
pub const CSV_HEADER: &str = "timestamp,user_key,query,vote,page,section,result_count,results,external_query,external_results,crawler_added,attempted,indexed,improved,agent_used_llm,agent_page_relevant,error,took_ms";

/// One displayed result captured by the client (or reconstructed from the
/// local index on the server) when the user dislikes a page.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct FeedbackResultItem {
    #[serde(default)]
    pub rank: usize,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub domain: String,
}

/// One CSV row of feedback. Serialized with a stable column order matching
/// [`CSV_HEADER`].
#[derive(Debug, Clone, Default)]
pub struct FeedbackRecord {
    /// Unix seconds (formatted as ISO-8601 UTC in the CSV).
    pub timestamp: i64,
    pub user_key: String,
    pub query: String,
    pub vote: String,
    pub page: usize,
    pub section: String,
    pub result_count: usize,
    pub results: Vec<FeedbackResultItem>,
    pub external_query: String,
    pub external_results: usize,
    pub crawler_added: usize,
    pub attempted: usize,
    pub indexed: usize,
    pub improved: bool,
    pub agent_used_llm: bool,
    pub agent_page_relevant: Option<bool>,
    pub error: String,
    pub took_ms: u64,
}

/// JSON response returned by `POST /api/v1/live-feedback`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LiveFeedbackOut {
    pub ok: bool,
    pub vote: String,
    pub logged: bool,
    pub csv: String,
    /// True on dislike: the client should refresh the results page once.
    pub refresh: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_query: Option<String>,
    pub external_results: usize,
    /// Top external results inserted into (or found in) the crawler DB queue.
    pub crawler_added: usize,
    /// Unindexed external results fetched immediately.
    pub attempted: usize,
    /// Fresh pages appended to the live index and persisted.
    pub indexed: usize,
    /// True when the AI sorting agent produced an improved ordering for the
    /// refreshed candidate window (stored in the `sort:v2` cache).
    pub improved: bool,
    pub agent_used_llm: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_page_relevant: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub took_ms: u64,
}

/// Normalize a URL for index/queue comparison (same rule as search rescue).
pub fn url_key(url: &str) -> String {
    crawler::canonicalize_url(url)
        .unwrap_or_else(|| url.to_string())
        .trim_end_matches('/')
        .to_lowercase()
}

/// Collapse whitespace and truncate a user-supplied string.
pub fn clean_text(raw: &str, max_chars: usize) -> String {
    let joined = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(max_chars).collect()
}

/// Sanitize the displayed result snapshot sent by the client: cap at 50
/// entries, trim/collapse/truncate text fields, drop entries without a URL,
/// dedupe repeated URLs and fill missing ranks.
pub fn sanitize_results(items: Vec<FeedbackResultItem>) -> Vec<FeedbackResultItem> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in items.into_iter().take(50) {
        let url = clean_text(&item.url, 600);
        if url.is_empty() {
            continue;
        }
        if !seen.insert(url_key(&url)) {
            continue;
        }
        let domain = {
            let d = clean_text(&item.domain, 120);
            if d.is_empty() {
                reqwest::Url::parse(&url)
                    .ok()
                    .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
                    .unwrap_or_default()
            } else {
                d
            }
        };
        out.push(FeedbackResultItem {
            rank: if item.rank == 0 { out.len() + 1 } else { item.rank },
            title: clean_text(&item.title, 240),
            url,
            domain,
        });
    }
    out
}

/// Format Unix seconds as `YYYY-MM-DDTHH:MM:SSZ` (UTC) without external crates.
pub fn iso8601_utc(ts: i64) -> String {
    let ts = ts.max(0);
    let days = ts / 86_400;
    let secs = ts % 86_400;
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    // Howard Hinnant's civil_from_days algorithm (days since 1970-01-01).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    if mo <= 2 {
        y += 1;
    }
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

/// Escape one CSV field (RFC 4180 style, newlines flattened to spaces so each
/// record stays on one physical line).
pub fn csv_escape(field: &str) -> String {
    let clean = field.replace(['\r', '\n'], " ");
    if clean.contains(',') || clean.contains('"') {
        format!("\"{}\"", clean.replace('"', "\"\""))
    } else {
        clean
    }
}

fn csv_line(fields: &[String]) -> String {
    fields
        .iter()
        .map(|f| csv_escape(f))
        .collect::<Vec<_>>()
        .join(",")
}

/// Format a feedback record as one CSV line (matching [`CSV_HEADER`]).
pub fn record_to_csv_line(record: &FeedbackRecord) -> String {
    let results_cell = if record.vote == "dislike" && !record.results.is_empty() {
        serde_json::to_string(&record.results).unwrap_or_default()
    } else {
        String::new()
    };
    let relevant_cell = match record.agent_page_relevant {
        Some(true) => "true".to_string(),
        Some(false) => "false".to_string(),
        None => String::new(),
    };
    let fields = vec![
        iso8601_utc(record.timestamp),
        record.user_key.clone(),
        record.query.clone(),
        record.vote.clone(),
        record.page.to_string(),
        record.section.clone(),
        record.result_count.to_string(),
        results_cell,
        record.external_query.clone(),
        record.external_results.to_string(),
        record.crawler_added.to_string(),
        record.attempted.to_string(),
        record.indexed.to_string(),
        record.improved.to_string(),
        record.agent_used_llm.to_string(),
        relevant_cell,
        record.error.clone(),
        record.took_ms.to_string(),
    ];
    csv_line(&fields)
}

/// Append one feedback record to the CSV user log, creating the file and
/// writing the header on first use. Callers serialize appends (server uses the
/// feedback mutex).
pub fn append_record(path: &Path, record: &FeedbackRecord) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let needs_header = match fs::metadata(path) {
        Ok(m) => m.len() == 0,
        Err(_) => true,
    };
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    if needs_header {
        writeln!(file, "{CSV_HEADER}").map_err(|e| e.to_string())?;
    }
    writeln!(file, "{}", record_to_csv_line(record)).map_err(|e| e.to_string())?;
    file.flush().map_err(|e| e.to_string())?;
    Ok(())
}

/// Parse one RFC-4180-ish CSV line into fields (handles quoted commas and
/// doubled quotes). Newlines are flattened on write so line-based parsing is
/// sufficient.
pub fn parse_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else {
            match c {
                ',' => {
                    fields.push(std::mem::take(&mut cur));
                }
                '"' if cur.is_empty() => {
                    in_quotes = true;
                }
                _ => cur.push(c),
            }
        }
    }
    fields.push(cur);
    fields
}

/// Read the CSV log as header-keyed rows (header names from the first line).
pub fn read_rows(path: &Path) -> Vec<HashMap<String, String>> {
    let Ok(file) = fs::File::open(path) else {
        return Vec::new();
    };
    let reader = BufReader::new(file);
    let mut lines = reader.lines().map_while(Result::ok);
    let Some(header_line) = lines.next() else {
        return Vec::new();
    };
    let header = parse_csv_line(header_line.trim_end_matches('\r'));
    let mut rows = Vec::new();
    for line in lines {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let cols = parse_csv_line(line);
        let mut row = HashMap::new();
        for (i, name) in header.iter().enumerate() {
            row.insert(name.clone(), cols.get(i).cloned().unwrap_or_default());
        }
        rows.push(row);
    }
    rows
}

/// Read recent rows belonging to one user key, newest first.
pub fn recent_user_rows(
    path: &Path,
    user_key: &str,
    limit: usize,
) -> (usize, Vec<HashMap<String, String>>) {
    let rows = read_rows(path);
    let mut mine: Vec<HashMap<String, String>> = rows
        .into_iter()
        .filter(|r| r.get("user_key").map(|v| v.as_str()) == Some(user_key))
        .collect();
    let total = mine.len();
    mine.reverse();
    mine.truncate(limit.min(200));
    (total, mine)
}

/// Build the keyless external-engine query for a disliked result page.
/// Prefers the shared operator-stripping rescue query; for explicit site/
/// domain filters (which rescue refuses) keeps the operator's value (e.g.
/// `store.steampowered.com`) plus any other words so external engines still
/// return relevant pages.
pub fn external_search_query(raw: &str) -> Option<String> {
    if let Some(q) = search_rescue::external_query(raw, None) {
        return Some(q);
    }
    const OPS: &[&str] = &[
        "site:", "-site:", "domain:", "-domain:", "host:", "-host:", "intitle:",
        "title:", "inurl:", "filetype:", "ext:", "lang:", "before:", "after:",
        "since:", "until:", "topic:", "cat:",
    ];
    let mut words: Vec<String> = Vec::new();
    for word in raw.split_whitespace() {
        let lower = word.to_lowercase();
        if let Some(op) = OPS.iter().find(|p| lower.starts_with(**p)) {
            let value = &word[op.len()..];
            let value = value
                .trim_matches('"')
                .trim_start_matches("http://")
                .trim_start_matches("https://")
                .trim_end_matches('/');
            if !value.is_empty() && !value.starts_with('-') {
                words.push(value.to_string());
            }
        } else {
            let cleaned = word.trim_matches('"').trim_start_matches('-');
            if !cleaned.is_empty() {
                words.push(cleaned.to_string());
            }
        }
    }
    let text = words
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() || !text.chars().any(|c| c.is_alphanumeric()) {
        return None;
    }
    Some(text.chars().take(120).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn iso8601_formats_utc_timestamps() {
        assert_eq!(iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601_utc(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(iso8601_utc(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn csv_escape_and_parse_roundtrip_with_commas_and_quotes() {
        let fields = vec![
            "hello, world".to_string(),
            "say \"hi\"".to_string(),
            "plain".to_string(),
            "line\nbreak".to_string(),
        ];
        let line = csv_line(&fields);
        assert!(!line.contains('\n'));
        let parsed = parse_csv_line(&line);
        assert_eq!(
            parsed,
            vec![
                "hello, world".to_string(),
                "say \"hi\"".to_string(),
                "plain".to_string(),
                "line break".to_string(),
            ]
        );
    }

    #[test]
    fn like_logs_vote_without_results_and_dislike_logs_results_json() {
        let results = vec![FeedbackResultItem {
            rank: 1,
            title: "Example, Inc.".into(),
            url: "https://example.ir/a?x=1&y=2".into(),
            domain: "example.ir".into(),
        }];
        let like = FeedbackRecord {
            timestamp: 1_700_000_000,
            user_key: "gabc".into(),
            query: "steam".into(),
            vote: "like".into(),
            result_count: 1,
            results: results.clone(),
            ..Default::default()
        };
        let like_cols = parse_csv_line(&record_to_csv_line(&like));
        let header: Vec<&str> = CSV_HEADER.split(',').collect();
        assert_eq!(like_cols.len(), header.len());
        let idx = |name: &str| header.iter().position(|h| *h == name).unwrap();
        assert_eq!(like_cols[idx("vote")], "like");
        assert_eq!(like_cols[idx("results")], "");
        assert_eq!(like_cols[idx("timestamp")], "2023-11-14T22:13:20Z");

        let mut dislike = like.clone();
        dislike.vote = "dislike".into();
        let dislike_cols = parse_csv_line(&record_to_csv_line(&dislike));
        assert_eq!(dislike_cols[idx("vote")], "dislike");
        let logged: Vec<FeedbackResultItem> =
            serde_json::from_str(&dislike_cols[idx("results")]).unwrap();
        assert_eq!(logged[0].title, "Example, Inc.");
    }

    #[test]
    fn write_and_read_feedback_csv_roundtrip() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir: PathBuf = std::env::temp_dir().join(format!(
            "begard-live-feedback-test-{}-{stamp}",
            std::process::id()
        ));
        let path = dir.join(FEEDBACK_FILE);
        let results = vec![FeedbackResultItem {
            rank: 1,
            title: "A \"quoted\", title".into(),
            url: "https://example.ir/page?q=1,2".into(),
            domain: "example.ir".into(),
        }];
        let like = FeedbackRecord {
            timestamp: 1_700_000_000,
            user_key: "u7".into(),
            query: "مثال".into(),
            vote: "like".into(),
            page: 0,
            section: "all".into(),
            result_count: 1,
            results: results.clone(),
            ..Default::default()
        };
        let mut dislike = like.clone();
        dislike.vote = "dislike".into();
        dislike.external_query = "example official".into();
        dislike.external_results = 20;
        dislike.crawler_added = 20;
        dislike.attempted = 12;
        dislike.indexed = 9;
        dislike.improved = true;
        dislike.agent_used_llm = true;
        dislike.agent_page_relevant = Some(true);
        dislike.took_ms = 1234;
        append_record(&path, &like).unwrap();
        append_record(&path, &dislike).unwrap();
        let rows = read_rows(&path);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("vote").unwrap(), "like");
        assert_eq!(rows[0].get("results").unwrap(), "");
        assert_eq!(rows[1].get("vote").unwrap(), "dislike");
        assert_eq!(rows[1].get("crawler_added").unwrap(), "20");
        assert_eq!(rows[1].get("improved").unwrap(), "true");
        assert_eq!(rows[1].get("agent_page_relevant").unwrap(), "true");
        let parsed_results: Vec<FeedbackResultItem> =
            serde_json::from_str(rows[1].get("results").unwrap()).unwrap();
        assert_eq!(parsed_results[0].title, "A \"quoted\", title");
        assert_eq!(parsed_results[0].url, "https://example.ir/page?q=1,2");
        // Only the file header is written once even across appends.
        let raw = std::fs::read_to_string(&path).unwrap();
        assert_eq!(raw.matches("timestamp,user_key").count(), 1);
        let (total, mine) = recent_user_rows(&path, "u7", 10);
        assert_eq!(total, 2);
        assert_eq!(mine.len(), 2);
        assert_eq!(mine[0].get("vote").unwrap(), "dislike");
        let (other_total, _) = recent_user_rows(&path, "u8", 10);
        assert_eq!(other_total, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_results_dedupes_and_truncates() {
        let items = vec![
            FeedbackResultItem {
                rank: 0,
                title: "  One \n title  ".into(),
                url: "https://Example.ir/a/".into(),
                domain: "".into(),
            },
            FeedbackResultItem {
                rank: 2,
                title: "dup".into(),
                url: "https://example.ir/a".into(),
                domain: "example.ir".into(),
            },
            FeedbackResultItem {
                rank: 0,
                title: "no url".into(),
                url: "   ".into(),
                domain: "".into(),
            },
            FeedbackResultItem {
                rank: 3,
                title: "x".repeat(400),
                url: "https://two.ir/page".into(),
                domain: "two.ir".into(),
            },
        ];
        let clean = sanitize_results(items);
        assert_eq!(clean.len(), 2);
        assert_eq!(clean[0].rank, 1);
        assert_eq!(clean[0].title, "One title");
        assert_eq!(clean[0].domain, "example.ir");
        assert_eq!(clean[1].rank, 3);
        assert_eq!(clean[1].title.chars().count(), 240);
    }

    #[test]
    fn external_query_strips_operators_and_handles_site_filter() {
        assert_eq!(
            external_search_query("  \"visual studio code\" filetype:pdf  "),
            Some("visual studio code".to_string())
        );
        assert_eq!(
            external_search_query("site:store.steampowered.com steam deck"),
            Some("store.steampowered.com steam deck".to_string())
        );
        assert_eq!(external_search_query("   "), None);
    }
}
