//! In-memory inverted index with field-weighted BM25F scoring.
//! (Phase 2 replaces storage with segment/Tantivy-backed postings;
//! scoring math and the tokenizer contract stay the same.)

use crate::learn::{learn_from_docs, LearnModel};
use crate::lexicon::Lexicon;
use crate::query_intel::{self, QueryIntel};
use crate::rank_features;
use crate::tokenizer::{is_stopword, normalize, tokenize};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Stored body text cap per document. Passages/AI excerpts/learning all use
/// well under this prefix, while full 100k-char pages multiplied the index's
/// token memory and JSON/SQLite footprint many times over.
pub const MAX_DOC_BODY_CHARS: usize = 6_000;

/// Stored outbound-link cap per document. Homepages often declare hundreds
/// of links (121MB in the live corpus before this cap) but the frontier only
/// needs the first high-value links for site/page discovery.
pub const MAX_DOC_OUTLINKS: usize = 120;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Doc {
    pub id: usize,
    pub url: String,
    pub domain: String,
    pub title: String,
    pub meta_desc: String,
    pub headings: String,
    pub body: String,
    #[serde(default)]
    pub lang: String,
    /// article:published_time / og date when the page declares one (ISO-ish).
    #[serde(default)]
    pub published_at: String,
    /// Outbound links found on this page (the crawl link graph). Persisted so
    /// new-site discovery can reuse indexed pages' links without refetching.
    /// Empty for docs indexed before this field existed (backfilled on demand).
    #[serde(default)]
    pub outlinks: Vec<String>,
    /// Safe Search tag: true when the page was classified as pornographic,
    /// immoral or violent (see `safe_search`). Persisted to SQLite
    /// `docs.unsafe` and `docs.json` under the key `"unsafe"`.
    #[serde(default, rename = "unsafe")]
    pub unsafe_flag: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct Posting {
    title: u32,
    meta: u32,
    headings: u32,
    body: u32,
}

const W_TITLE: f64 = 5.0;
const W_META: f64 = 3.0;
const W_HEADINGS: f64 = 3.0;
const W_BODY: f64 = 1.0;
const K1: f64 = 1.5;
const B: f64 = 0.75;

pub struct Index {
    docs: Vec<Doc>,
    postings: HashMap<String, Vec<(usize, Posting)>>,
    /// (title_len, meta_len, headings_len, body_len) per doc, in tokens
    field_lens: Vec<(usize, usize, usize, usize)>,
    avg_field_lens: (f64, f64, f64, f64),
    /// Char n-gram (3–4) term frequencies per doc position — the semantic layer.
    gram_tf: Vec<HashMap<String, u32>>,
    gram_df: HashMap<String, usize>,
    gram_postings: HashMap<String, Vec<usize>>,
    gram_norms: Vec<f64>,
    /// doc.id -> position in `docs` (avoids O(N) scans per posting).
    pos_by_id: HashMap<usize, usize>,
    /// Surface title n-grams (1–3 words) with document frequency, sorted
    /// lexicographically for binary-search prefix completion.
    title_phrases: Vec<(String, u32)>,
    /// Tokenized body sentences per doc position (precomputed once so the
    /// passage-bonus loop doesn't re-tokenize every sentence on each query).
    sentences: Vec<Vec<Vec<String>>>,
    /// Full concatenated field tokens per doc (for fast exact-phrase checks).
    doc_tokens: Vec<Vec<String>>,
    /// Automatically learned vocabulary + term associations (from the corpus).
    learned: LearnModel,
    /// File-backed curated + auto-grown bilingual lexicon / semantic network.
    lexicon: Lexicon,
    /// Inbound-domain link popularity per doc (`ln(1 + distinct linking
    /// domains)`), a small authority tie-breaker from persisted outlinks.
    authority: Vec<f64>,
    /// Heuristic document completeness prior (title/meta/headings/body),
    /// used as a tiny universal ranking tie-breaker.
    quality: Vec<f64>,
    /// `published_at` parsed to days since Unix epoch (for news freshness).
    published_days: Vec<Option<i64>>,
    /// Host-label tokens (domain split on `.`/`-`) -> doc positions. Lets
    /// navigational/brand queries match the site's own name even when the
    /// Latin domain token never appears in the page text (`uca` -> uca.ac.ir,
    /// `digiato` -> digiato.com, `donya e eqtesad` -> donya-e-eqtesad.com).
    host_postings: HashMap<String, Vec<usize>>,
    /// Exact host labels per doc (for a stronger exact-label match).
    host_labels: Vec<Vec<String>>,
    /// Tokenized titles per doc position (for exact title-phrase checks).
    title_tokens: Vec<Vec<String>>,
    /// Dominant topic label per document/domain from the growing lexicon.
    domain_topics: Vec<String>,
    /// Precomputed `is_low_value_doc` per doc position: evaluating it inside
    /// every posting loop lowercased each candidate body repeatedly and made
    /// multi-term queries seconds instead of milliseconds.
    low_value: Vec<bool>,
}

/// Structure of a user query after operator parsing:
/// `site:d` filter, `"exact phrase"` requirements, `-term` exclusions,
/// `intitle:term` requirements, and ordinary terms.
#[derive(Debug, Default, Clone)]
pub struct ParsedQuery {
    pub site: Option<String>,
    pub excluded_sites: Vec<String>,
    pub inurl: Vec<String>,
    pub filetype: Option<String>,
    pub lang: Option<String>,
    pub topic: Option<String>,
    pub before: Option<i64>,
    pub after: Option<i64>,
    pub phrases: Vec<Vec<String>>,
    pub terms: Vec<String>,
    pub excluded: Vec<String>,
    pub intitle: Vec<String>,
}

/// Parse search operators: `site:domain`, `"exact phrase"`, `-term`,
/// `intitle:term`. Unbalanced quotes are treated as ordinary characters.
pub fn parse_query(raw: &str) -> ParsedQuery {
    let mut q = ParsedQuery::default();
    let mut rest = String::new();
    let mut in_quote = false;
    let mut quoted = String::new();
    for c in raw.chars() {
        if c == '"' {
            if in_quote {
                let p = tokenize(&quoted);
                if !p.is_empty() {
                    q.phrases.push(p);
                }
                quoted.clear();
            }
            in_quote = !in_quote;
        } else if in_quote {
            quoted.push(c);
        } else {
            rest.push(c);
        }
    }
    if in_quote && !quoted.trim().is_empty() {
        rest.push(' ');
        rest.push_str(&quoted);
    }
    for word in rest.split_whitespace() {
        let lower = word.to_lowercase();
        if let Some(dom) = lower
            .strip_prefix("site:")
            .or_else(|| lower.strip_prefix("domain:"))
            .or_else(|| lower.strip_prefix("host:"))
        {
            let dom = dom
                .trim()
                .split('/')
                .next()
                .unwrap_or("")
                .trim_start_matches("www.");
            if !dom.is_empty() {
                q.site = Some(dom.to_string());
            }
            continue;
        }
        if let Some(dom) = lower
            .strip_prefix("-site:")
            .or_else(|| lower.strip_prefix("-domain:"))
        {
            let dom = dom
                .trim()
                .split('/')
                .next()
                .unwrap_or("")
                .trim_start_matches("www.");
            if !dom.is_empty() {
                q.excluded_sites.push(dom.to_string());
            }
            continue;
        }
        if let Some(t) = lower
            .strip_prefix("intitle:")
            .or_else(|| lower.strip_prefix("title:"))
        {
            q.intitle.extend(tokenize(t));
            continue;
        }
        if let Some(t) = lower.strip_prefix("inurl:") {
            let t = t.trim().trim_matches('"').to_string();
            if !t.is_empty() {
                q.inurl.push(t);
            }
            continue;
        }
        if let Some(t) = lower.strip_prefix("filetype:").or_else(|| lower.strip_prefix("ext:")) {
            let t = t.trim().trim_start_matches('.').to_string();
            if !t.is_empty() {
                q.filetype = Some(t);
            }
            continue;
        }
        if let Some(t) = lower.strip_prefix("lang:") {
            let t = t.trim().to_string();
            if !t.is_empty() {
                q.lang = Some(t);
            }
            continue;
        }
        if let Some(t) = lower.strip_prefix("topic:").or_else(|| lower.strip_prefix("cat:")) {
            let t = t.trim().to_string();
            if !t.is_empty() {
                q.topic = Some(t);
            }
            continue;
        }
        if let Some(t) = lower
            .strip_prefix("before:")
            .or_else(|| lower.strip_prefix("until:"))
        {
            let norm = normalize(t.trim());
            if let Some(d) = parse_date_days(&norm) {
                q.before = Some(d);
            }
            continue;
        }
        if let Some(t) = lower.strip_prefix("after:").or_else(|| lower.strip_prefix("since:")) {
            let norm = normalize(t.trim());
            if let Some(d) = parse_date_days(&norm) {
                q.after = Some(d);
            }
            continue;
        }
        if let Some(t) = word.strip_prefix('-') {
            if t.chars().count() > 1 {
                let toks = tokenize(t);
                if !toks.is_empty() {
                    q.excluded.extend(toks);
                    continue;
                }
            }
        }
        q.terms.extend(tokenize(word));
    }
    q
}

fn url_extension(url: &str) -> String {
    let Ok(u) = reqwest::Url::parse(url) else {
        return String::new();
    };
    let last = u.path().rsplit('/').next().unwrap_or("");
    match last.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() && ext.len() <= 8 => ext.to_lowercase(),
        _ => String::new(),
    }
}

fn host_matches(domain: &str, target: &str) -> bool {
    let d = domain.trim_start_matches("www.").to_lowercase();
    let t = target.trim_start_matches("www.").to_lowercase();
    t == d || t.ends_with(&format!(".{d}"))
}

/// Document-level query filters: `site:`/`-site:` domain (subdomains
/// included), `inurl:` substrings, `filetype:`/`ext:`, `lang:`, and
/// `before:`/`after:` publication-date bounds (YYYY-MM-DD).
pub fn doc_matches_query_filters(doc: &Doc, q: &ParsedQuery) -> bool {
    if let Some(dom) = &q.site {
        if !host_matches(dom, &doc.domain) {
            return false;
        }
    }
    for dom in &q.excluded_sites {
        if host_matches(dom, &doc.domain) {
            return false;
        }
    }
    if !q.inurl.is_empty() {
        let url = doc.url.to_lowercase();
        if !q.inurl.iter().all(|needle| url.contains(needle)) {
            return false;
        }
    }
    if let Some(ft) = &q.filetype {
        let ext = url_extension(&doc.url);
        let ok = if matches!(ft.as_str(), "html" | "htm") {
            ext.is_empty() || ext == "html" || ext == "htm"
        } else {
            ext == *ft
        };
        if !ok {
            return false;
        }
    }
    if let Some(lang) = &q.lang {
        let l = doc.lang.to_lowercase();
        if !(l == *lang || l.starts_with(&format!("{lang}-")) || l.starts_with(&format!("{lang}_"))) {
            return false;
        }
    }
    if q.before.is_some() || q.after.is_some() {
        let Some(days) = parse_date_days(&doc.published_at) else {
            return false;
        };
        if let Some(b) = q.before {
            if days >= b {
                return false;
            }
        }
        if let Some(a) = q.after {
            if days <= a {
                return false;
            }
        }
    }
    true
}

/// The terms a parsed query contributes to scoring, passage selection, and
/// snippet/title highlighting: ordinary terms (with stopword removal only on
/// long natural-language queries), plus quoted-phrase tokens and `intitle:`
/// terms, deduped in order. `site:`/`-excluded` never appear here.
pub fn scoring_terms(parsed: &ParsedQuery) -> Vec<String> {
    let mut terms = parsed.terms.clone();
    // Question scaffolding and function words are never content: drop them
    // whenever the query still has a content term, regardless of length, so
    // «ماینکرفت چیست» searches for ماینکرفت instead of requiring «چیست» on
    // the page (which used to return unrelated "what is ..." pages). A query
    // made only of stopwords keeps its original terms.
    let content: Vec<String> = terms
        .iter()
        .filter(|t| !is_stopword(t))
        .cloned()
        .collect();
    if !content.is_empty() {
        terms = content;
    }
    for ph in &parsed.phrases {
        terms.extend(ph.iter().cloned());
    }
    terms.extend(parsed.intitle.iter().cloned());
    let mut seen = HashSet::new();
    terms.retain(|t| seen.insert(t.clone()));
    terms
}

/// Do all quoted phrases occur as contiguous token sequences in the doc?
/// (Slow reference implementation; the index uses its precomputed
/// `doc_tokens` via `matches_phrases_at`.)
#[cfg(test)]
fn doc_matches_phrases(doc: &Doc, phrases: &[Vec<String>]) -> bool {
    if phrases.is_empty() {
        return true;
    }
    let toks = tokenize(&format!(
        "{} {} {} {}",
        doc.title, doc.meta_desc, doc.headings, doc.body
    ));
    phrases.iter().all(|ph| {
        ph.is_empty() || toks.windows(ph.len()).any(|w| w == ph.as_slice())
    })
}

/// Surface words of a title (normalized, punctuation-trimmed).
fn surface_words(text: &str) -> Vec<String> {
    normalize(text)
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\u{200C}')
                .to_string()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// Bounded Levenshtein distance over chars (returns max+1 when exceeded).
fn edit_distance(a: &str, b: &str, max: usize) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        let mut row_min = cur[0];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
            row_min = row_min.min(cur[j + 1]);
        }
        if row_min > max {
            return max + 1;
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Character n-grams (3 and 4) over tokenized words — fuzzy/semantic matching
/// for morphological variants and out-of-vocabulary forms.
fn char_grams(text: &str) -> HashMap<String, u32> {
    let mut m: HashMap<String, u32> = HashMap::new();
    for tok in tokenize(text) {
        let chars: Vec<char> = tok.chars().collect();
        for n in [3usize, 4usize] {
            if chars.len() >= n {
                for w in chars.windows(n) {
                    let g: String = w.iter().collect();
                    *m.entry(g).or_insert(0) += 1;
                }
            }
        }
    }
    m
}

// Synonym / translation expansions now live in `src/lexicon.rs` and the
// editable JSON lexicon (`seeds/lexicon.json` + `data/lexicon.json`).

/// Action / question / qualifier words that express search intent rather
/// than the subject of the query. They are optional for coverage filtering
/// (so «خرید vps ارزان» requires VPS content, not the literal word «خرید»)
/// but still add score and title-coverage boosts.
fn is_intent_word(term: &str) -> bool {
    let t: String = term
        .chars()
        .filter(|&c| c != '\u{200C}' && c != '؟' && c != '?')
        .collect();
    matches!(
        t.as_str(),
        "دانلود" | "خرید" | "فروش" | "سفارش" | "نصب" | "دریافت"
        | "بهترین" | "جدید" | "جدیدترین" | "ارزان" | "ارزانترین" | "رایگان"
        | "آموزش" | "آموزشی" | "چیست" | "چگونه" | "چطور" | "چرا" | "آیا" | "کدام" | "معرفی"
        | "بررسی" | "مقایسه" | "راهنما" | "راهنمای" | "روش" | "چیه" | "کدوم"
        | "download" | "buy" | "cheap" | "price" | "best" | "free" | "tutorial" | "how"
        | "what" | "review" | "guide"
    )
}

/// Split text into sentence byte-ranges (delimiters . ! ? ؟ and newlines).
fn sentence_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0usize;
    for (i, c) in text.char_indices() {
        if matches!(c, '.' | '!' | '?' | '\n' | '؟') {
            let end = i + c.len_utf8();
            if text[start..end].trim().chars().count() > 15 {
                ranges.push((start, end));
            }
            start = end;
        }
    }
    if start < text.len() && text[start..].trim().chars().count() > 15 {
        ranges.push((start, text.len()));
    }
    if ranges.is_empty() && !text.is_empty() {
        ranges.push((0, text.len()));
    }
    ranges
}

fn count_terms(text: &str) -> HashMap<String, u32> {
    let mut m = HashMap::new();
    for t in tokenize(text) {
        *m.entry(t).or_insert(0) += 1;
    }
    m
}

fn count_token_slice(tokens: &[String]) -> HashMap<String, u32> {
    let mut m = HashMap::new();
    for t in tokens {
        *m.entry(t.clone()).or_insert(0) += 1;
    }
    m
}

fn canon_domain(d: &str) -> String {
    d.trim_start_matches("www.").to_lowercase()
}

/// Parse the leading `YYYY-MM-DD` of an ISO-ish date into days since the
/// Unix epoch. Returns `None` when absent or malformed.
pub fn parse_date_days(s: &str) -> Option<i64> {
    let b = s.trim().as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let m: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Civil date -> days since 1970-01-01 (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe - 719468)
}

fn today_days() -> i64 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    secs.div_euclid(86_400)
}

fn current_year() -> i64 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    1970 + secs.div_euclid(31_556_952)
}

/// Does the query ask for fresh/time-sensitive content? (news / today /
/// latest / new / recent year …). Freshness boosts apply only when this is true.
pub fn freshness_intent(terms: &[String]) -> bool {
    const WORDS: &[&str] = &[
        "اخبار", "خبر", "جدید", "جدیدترین", "امروز", "آخرین", "فوری", "تازه",
        "بهروز", "روز", "هفته", "news", "latest", "today", "breaking", "new",
        "recent", "updated",
    ];
    let year = current_year();
    terms.iter().any(|t| {
        WORDS.contains(&t.as_str())
            || (t.len() == 4
                && t.bytes().all(|b| b.is_ascii_digit())
                && matches!(t.parse::<i64>(), Ok(n) if (year - 1..=year + 1).contains(&n)))
    })
}

/// Completeness prior in ~[0, 3.2]: real titles/meta/headings and a
/// substantive body beat thin/empty pages; used only as a small tie-breaker.
fn doc_quality(doc: &Doc) -> f64 {
    let tc = doc.title.chars().count();
    let bc = doc.body.chars().count();
    let q_title = if tc >= 8 { 1.2 } else if tc >= 3 { 0.7 } else { 0.0 };
    let mc = doc.meta_desc.chars().count();
    let q_meta = if mc >= 30 { 0.6 } else if mc > 0 { 0.3 } else { 0.0 };
    let q_head = if !doc.headings.trim().is_empty() { 0.4 } else { 0.0 };
    let q_body = if bc >= 600 {
        1.0
    } else if bc >= 200 {
        0.6
    } else if bc >= 60 {
        0.25
    } else {
        0.0
    };
    q_title + q_meta + q_head + q_body
}

/// Lightweight domain authority: how many distinct indexed domains link to a
/// document's domain (uses the outlinks persisted by the crawler). `ln(1+n)`
/// so a handful of links is a gentle tie-breaker, not a ranking takeover.
fn compute_authority(docs: &[Doc]) -> Vec<f64> {
    let known: HashSet<String> = docs.iter().map(|d| canon_domain(&d.domain)).collect();
    let mut inlinks: HashMap<String, HashSet<String>> = HashMap::new();
    for d in docs {
        let src = canon_domain(&d.domain);
        for link in &d.outlinks {
            let Ok(u) = reqwest::Url::parse(link) else { continue };
            let Some(host) = u.host_str() else { continue };
            let dst = canon_domain(host);
            if dst != src && known.contains(&dst) {
                inlinks.entry(dst).or_default().insert(src.clone());
            }
        }
    }
    docs.iter()
        .map(|d| {
            let h = canon_domain(&d.domain);
            let n = inlinks.get(&h).map(|s| s.len()).unwrap_or(0) as f64;
            (1.0 + n).ln()
        })
        .collect()
}

/// Dominant topic for one document from the growing lexicon. Distinct tokens
/// only (per field) so a repeated body word can't dominate purely by
/// frequency; title/headings intentionally outweigh body chrome.
fn doc_domain_topic(doc: &Doc, lexicon: &Lexicon) -> String {
    let mut topic_scores: HashMap<String, f64> = HashMap::new();
    let topic_body: String = doc.body.chars().take(1500).collect();
    for (text, weight) in [
        (doc.title.as_str(), 3.0_f64),
        (doc.headings.as_str(), 2.0),
        (doc.meta_desc.as_str(), 2.0),
        (topic_body.as_str(), 1.0),
    ] {
        let mut seen = HashSet::new();
        for tok in tokenize(text) {
            if !seen.insert(tok.clone()) {
                continue;
            }
            if let Some(e) = lexicon.get(&tok) {
                if !e.topic.is_empty() {
                    *topic_scores.entry(e.topic.clone()).or_insert(0.0) += weight;
                }
            }
        }
    }
    let mut best: Option<(String, f64)> = None;
    for (t, v) in topic_scores {
        if best.as_ref().map(|(_, bv)| v > *bv).unwrap_or(true) {
            best = Some((t, v));
        }
    }
    best.map(|(t, _)| t).unwrap_or_default()
}

impl Index {
    pub fn from_docs(docs: Vec<Doc>) -> Self {
        let lexicon = Lexicon::load_runtime();
        Self::from_docs_with_lexicon(docs, lexicon)
    }

    /// Build an index with an explicit lexicon (tests, CLI batch growth).
    pub fn from_docs_with_lexicon(docs: Vec<Doc>, lexicon: Lexicon) -> Self {
        let mut docs = docs;
        // Bound stored corpus size per document (older crawls stored full
        // 100k-char bodies and every outlink, which dominated RAM/disk).
        for d in docs.iter_mut() {
            if d.body.len() > MAX_DOC_BODY_CHARS {
                d.body = d.body.chars().take(MAX_DOC_BODY_CHARS).collect();
            }
            if d.outlinks.len() > MAX_DOC_OUTLINKS {
                d.outlinks.truncate(MAX_DOC_OUTLINKS);
            }
        }
        // Self-heal MediaWiki docs indexed before extraction dropped the
        // interlanguage/chrome prefix: article text should start at
        // «از ویکی‌پدیا…» rather than after hundreds of language links.
        for d in docs.iter_mut() {
            if d.domain.contains("wikipedia.org") || d.domain.contains("wiktionary.org") {
                for marker in ["از ویکی‌پدیا، دانشنامهٔ آزاد", "از ویکی‌نبشته", "از ویکی‌واژه"] {
                    if let Some(pos) = d.body.find(marker) {
                        if pos > 0 {
                            d.body = d.body[pos..].to_string();
                        }
                        break;
                    }
                }
            }
        }
        // Backfill the Safe Search tag for documents loaded from older
        // `docs.json` files that predate the field (deterministic, cheap).
        crate::safe_search::backfill_docs(&mut docs);
        // Self-heal duplicate document ids (older crawl/seed paths could
        // assign colliding ids). Postings are keyed by doc id, so duplicates
        // would make one page's text resolve to another page's position in
        // the index (wrong results). Reassign fresh ids to later duplicates.
        {
            let mut seen_ids: HashSet<usize> = HashSet::new();
            let mut next_id = docs.iter().map(|d| d.id + 1).max().unwrap_or(0);
            for d in docs.iter_mut() {
                if !seen_ids.insert(d.id) {
                    d.id = next_id;
                    seen_ids.insert(next_id);
                    next_id += 1;
                }
            }
        }
        let learned = learn_from_docs(&docs);
        let authority = compute_authority(&docs);
        let quality: Vec<f64> = docs.iter().map(doc_quality).collect();
        let published_days: Vec<Option<i64>> = docs
            .iter()
            .map(|d| parse_date_days(&d.published_at))
            .collect();
        let mut postings: HashMap<String, Vec<(usize, Posting)>> = HashMap::new();
        let mut field_lens = Vec::with_capacity(docs.len());
        let mut totals = (0usize, 0usize, 0usize, 0usize);
        let mut all_doc_tokens: Vec<Vec<String>> = Vec::with_capacity(docs.len());

        for doc in &docs {
            // Tokenize each field once and reuse the result for postings,
            // field lengths and phrase/proximity tokens (previously the body
            // was tokenized in three separate passes per rebuild).
            let title_toks = tokenize(&doc.title);
            let meta_toks = tokenize(&doc.meta_desc);
            let head_toks = tokenize(&doc.headings);
            let body_toks = tokenize(&doc.body);
            let tf_title = count_token_slice(&title_toks);
            let tf_meta = count_token_slice(&meta_toks);
            let tf_head = count_token_slice(&head_toks);
            let tf_body = count_token_slice(&body_toks);
            let mut combined = Vec::with_capacity(
                title_toks.len() + meta_toks.len() + head_toks.len() + body_toks.len(),
            );
            combined.extend(title_toks);
            combined.extend(meta_toks);
            combined.extend(head_toks);
            combined.extend(body_toks);
            all_doc_tokens.push(combined);
            let lens = (
                tf_title.values().sum::<u32>() as usize,
                tf_meta.values().sum::<u32>() as usize,
                tf_head.values().sum::<u32>() as usize,
                tf_body.values().sum::<u32>() as usize,
            );
            totals.0 += lens.0;
            totals.1 += lens.1;
            totals.2 += lens.2;
            totals.3 += lens.3;
            field_lens.push(lens);

            let mut terms: Vec<&String> = tf_title.keys().collect();
            terms.extend(tf_meta.keys());
            terms.extend(tf_head.keys());
            terms.extend(tf_body.keys());
            terms.sort();
            terms.dedup();
            for term in terms {
                postings.entry(term.clone()).or_default().push((
                    doc.id,
                    Posting {
                        title: tf_title.get(term).copied().unwrap_or(0),
                        meta: tf_meta.get(term).copied().unwrap_or(0),
                        headings: tf_head.get(term).copied().unwrap_or(0),
                        body: tf_body.get(term).copied().unwrap_or(0),
                    },
                ));
            }
        }

        // Persian compounds are written both joined and spaced across the
        // web (`جاوااسکریپت` vs `جاوا اسکریپت`, `یادگیریماشین`). When a
        // joined token of >=6 Persian letters can be split into two tokens
        // that already exist in the vocabulary, add the document to both
        // split-part postings. This is the index-time mirror of the
        // query-time joined-compound split so both spellings meet.
        {
            let vocab: HashSet<String> = postings.keys().cloned().collect();
            let mut aliases: Vec<(String, String, String)> = Vec::new();
            for term in &vocab {
                let chars: Vec<char> = term.chars().collect();
                if chars.len() < 6
                    || !chars
                        .iter()
                        .all(|c| ('\u{0600}'..='\u{06FF}').contains(c))
                {
                    continue;
                }
                let mut best: Option<(usize, String, String)> = None;
                for cut in 3..=chars.len().saturating_sub(3) {
                    let left: String = chars[..cut].iter().collect();
                    let right: String = chars[cut..].iter().collect();
                    if left.chars().count() < 4 || right.chars().count() < 4 {
                        continue;
                    }
                    if vocab.contains(&left) && vocab.contains(&right) {
                        let balanced = left.chars().count().min(right.chars().count());
                        if best
                            .as_ref()
                            .map_or(true, |(b, _, _)| balanced > *b)
                        {
                            best = Some((balanced, left, right));
                        }
                    }
                }
                if let Some((_, left, right)) = best {
                    aliases.push((term.clone(), left, right));
                }
            }
            aliases.sort();
            for (whole, left, right) in aliases {
                let Some(list) = postings.get(&whole).cloned() else {
                    continue;
                };
                for (doc_id, p) in list {
                    for part in [&left, &right] {
                        let entry = postings.entry(part.clone()).or_default();
                        if let Some(existing) = entry.iter_mut().find(|(id, _)| *id == doc_id) {
                            existing.1.title += p.title;
                            existing.1.meta += p.meta;
                            existing.1.headings += p.headings;
                            existing.1.body += p.body;
                        } else {
                            entry.push((doc_id, p));
                        }
                    }
                }
            }
        }

        let n = docs.len().max(1) as f64;
        let avg = (totals.0 as f64 / n, totals.1 as f64 / n, totals.2 as f64 / n, totals.3 as f64 / n);

        // Semantic layer structures: char n-gram tf/df/postings + doc norms.
        let n_docs = docs.len().max(1) as f64;
        let mut gram_tf: Vec<HashMap<String, u32>> = Vec::with_capacity(docs.len());
        let mut gram_df: HashMap<String, usize> = HashMap::new();
        let mut gram_postings: HashMap<String, Vec<usize>> = HashMap::new();
        for (pos, doc) in docs.iter().enumerate() {
            // The char n-gram semantic layer is a fuzzy recall aid; indexing
            // the entire body of long articles dominated build time/memory
            // (tens of millions of grams). A bounded body prefix plus the
            // title/headings/meta gives the same recall at a fraction of the
            // cost; exact body terms are still covered by the postings index.
            let body_prefix: String = doc.body.chars().take(1200).collect();
            let g = char_grams(&format!("{} {} {} {}", doc.title, doc.headings, doc.meta_desc, body_prefix));
            for gram in g.keys() {
                *gram_df.entry(gram.clone()).or_insert(0) += 1;
                gram_postings.entry(gram.clone()).or_default().push(pos);
            }
            gram_tf.push(g);
        }
        let gram_norms: Vec<f64> = gram_tf
            .iter()
            .map(|g| {
                g.iter()
                    .map(|(gram, tf)| {
                        let df = gram_df.get(gram).copied().unwrap_or(1) as f64;
                        let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln();
                        let v = (*tf as f64) * idf;
                        v * v
                    })
                    .sum::<f64>()
                    .sqrt()
            })
            .collect();

        let mut title_phrase_counts: HashMap<String, u32> = HashMap::new();
        for doc in &docs {
            let words = surface_words(&doc.title);
            for n in 1..=3usize {
                for win in words.windows(n) {
                    *title_phrase_counts.entry(win.join(" ")).or_insert(0) += 1;
                }
            }
        }
        let mut title_phrases: Vec<(String, u32)> = title_phrase_counts.into_iter().collect();
        // Lexicographic order enables O(log n + k) prefix scans in `suggest`.
        title_phrases.sort_by(|a, b| a.0.cmp(&b.0));

        let pos_by_id: HashMap<usize, usize> =
            docs.iter().enumerate().map(|(i, d)| (d.id, i)).collect();

        let sentences: Vec<Vec<Vec<String>>> = docs
            .iter()
            .map(|doc| {
                // Passage scoring only needs the readable lead portion; very
                // long articles no longer add tens of thousands of sentence
                // tokens per rebuild.
                let body_lead: String = doc.body.chars().take(4000).collect();
                sentence_ranges(&body_lead)
                    .into_iter()
                    .map(|(s, e)| tokenize(&body_lead[s..e]))
                    .collect()
            })
            .collect();

        let doc_tokens: Vec<Vec<String>> = all_doc_tokens;
        let title_tokens: Vec<Vec<String>> = docs
            .iter()
            .map(|doc| tokenize(&doc.title))
            .collect();

        // Host-label index for navigational/brand matching. Labels are the
        // dot/hyphen separated ASCII labels of the canonical host, plus
        // tokenized forms (so `donya-e-eqtesad` -> donya, e, eqtesad).
        let mut host_postings: HashMap<String, Vec<usize>> = HashMap::new();
        let mut host_labels: Vec<Vec<String>> = Vec::with_capacity(docs.len());
        for (pos, doc) in docs.iter().enumerate() {
            let host = canon_domain(&doc.domain);
            let mut labels: Vec<String> = Vec::new();
            for label in host.split(|c| c == '.' || c == '-') {
                if label.is_empty() {
                    continue;
                }
                labels.push(label.to_string());
                for tok in tokenize(label) {
                    labels.push(tok);
                }
            }
            labels.sort();
            labels.dedup();
            for l in &labels {
                host_postings.entry(l.clone()).or_default().push(pos);
            }
            host_labels.push(labels);
        }

        // Dominant topic per doc from the growing lexicon. Distinct tokens
        // only (per field) so a repeated body word can't dominate purely by
        // frequency; title/headings intentionally outweigh body chrome.
        let domain_topics: Vec<String> = docs
            .iter()
            .map(|doc| doc_domain_topic(doc, &lexicon))
            .collect();

        let low_value: Vec<bool> = docs.iter().map(is_low_value_doc).collect();

        Index {
            docs,
            postings,
            field_lens,
            avg_field_lens: avg,
            gram_tf,
            gram_df,
            gram_postings,
            gram_norms,
            pos_by_id,
            title_phrases,
            sentences,
            doc_tokens,
            learned,
            lexicon,
            authority,
            quality,
            published_days,
            host_postings,
            host_labels,
            title_tokens,
            domain_topics,
            low_value,
        }
    }

    /// Incrementally append brand-new documents to the live index without a
    /// full corpus rebuild. A full rebuild at ~16k docs costs tens of seconds,
    /// which is unacceptable inside a synchronous search request; this updates
    /// every per-document structure the search loop uses (postings, field
    /// lengths, char n-gram semantic layer, sentences, title phrases, host
    /// labels, topics, quality/date/low-value flags and authority).
    /// Documents whose URL is already indexed (or empty) are skipped. Returns
    /// the final IDs of the added documents in insertion order.
    pub fn add_docs(&mut self, new_docs: Vec<Doc>) -> Vec<usize> {
        let mut added_ids: Vec<usize> = Vec::new();
        if new_docs.is_empty() {
            return added_ids;
        }
        let old_len = self.docs.len();
        let mut existing_urls: HashSet<String> = self
            .docs
            .iter()
            .map(|d| d.url.trim_end_matches('/').to_lowercase())
            .collect();
        let mut next_id = self.docs.iter().map(|d| d.id + 1).max().unwrap_or(0);
        let mut new_phrase_counts: HashMap<String, u32> = HashMap::new();

        for mut doc in new_docs {
            // Bound/normalize identically to the full builder.
            if doc.body.len() > MAX_DOC_BODY_CHARS {
                doc.body = doc.body.chars().take(MAX_DOC_BODY_CHARS).collect();
            }
            if doc.outlinks.len() > MAX_DOC_OUTLINKS {
                doc.outlinks.truncate(MAX_DOC_OUTLINKS);
            }
            if doc.domain.contains("wikipedia.org") || doc.domain.contains("wiktionary.org") {
                for marker in ["از ویکی‌پدیا، دانشنامهٔ آزاد", "از ویکی‌نبشته", "از ویکی‌واژه"] {
                    if let Some(pos) = doc.body.find(marker) {
                        if pos > 0 {
                            doc.body = doc.body[pos..].to_string();
                        }
                        break;
                    }
                }
            }
            // Tag newly crawled / rescued documents for Safe Search when
            // the caller did not already classify them.
            if !doc.unsafe_flag {
                doc.unsafe_flag = crate::safe_search::classify_doc(&doc).unsafe_flag;
            }
            let url_key = doc.url.trim_end_matches('/').to_lowercase();
            if url_key.is_empty() || !existing_urls.insert(url_key) {
                continue;
            }
            if doc.title.trim().is_empty() && doc.body.trim().is_empty() {
                continue;
            }
            doc.id = next_id;
            next_id += 1;
            let pos = self.docs.len();
            let doc_id = doc.id;

            // Tokenize each field once and reuse for postings, lengths and
            // phrase/proximity tokens.
            let title_toks = tokenize(&doc.title);
            let meta_toks = tokenize(&doc.meta_desc);
            let head_toks = tokenize(&doc.headings);
            let body_toks = tokenize(&doc.body);
            let tf_title = count_token_slice(&title_toks);
            let tf_meta = count_token_slice(&meta_toks);
            let tf_head = count_token_slice(&head_toks);
            let tf_body = count_token_slice(&body_toks);
            let mut combined = Vec::with_capacity(
                title_toks.len() + meta_toks.len() + head_toks.len() + body_toks.len(),
            );
            combined.extend(title_toks);
            combined.extend(meta_toks);
            combined.extend(head_toks);
            combined.extend(body_toks);
            self.doc_tokens.push(combined);
            self.field_lens.push((
                tf_title.values().sum::<u32>() as usize,
                tf_meta.values().sum::<u32>() as usize,
                tf_head.values().sum::<u32>() as usize,
                tf_body.values().sum::<u32>() as usize,
            ));

            let mut terms: Vec<String> = Vec::new();
            terms.extend(tf_title.keys().cloned());
            terms.extend(tf_meta.keys().cloned());
            terms.extend(tf_head.keys().cloned());
            terms.extend(tf_body.keys().cloned());
            terms.sort();
            terms.dedup();
            for term in &terms {
                let p = Posting {
                    title: tf_title.get(term.as_str()).copied().unwrap_or(0),
                    meta: tf_meta.get(term.as_str()).copied().unwrap_or(0),
                    headings: tf_head.get(term.as_str()).copied().unwrap_or(0),
                    body: tf_body.get(term.as_str()).copied().unwrap_or(0),
                };
                self.postings.entry(term.clone()).or_default().push((doc_id, p));
            }
            // Joined-compound split aliases (mirror of the query-time split).
            for term in &terms {
                let chars: Vec<char> = term.chars().collect();
                if chars.len() < 6
                    || !chars
                        .iter()
                        .all(|c| ('\u{0600}'..='\u{06FF}').contains(c))
                {
                    continue;
                }
                let mut best: Option<(usize, String, String)> = None;
                for cut in 3..=chars.len().saturating_sub(3) {
                    let left: String = chars[..cut].iter().collect();
                    let right: String = chars[cut..].iter().collect();
                    if left.chars().count() < 4 || right.chars().count() < 4 {
                        continue;
                    }
                    if self.postings.contains_key(&left) && self.postings.contains_key(&right) {
                        let balanced = left.chars().count().min(right.chars().count());
                        if best
                            .as_ref()
                            .map_or(true, |(b, _, _)| balanced > *b)
                        {
                            best = Some((balanced, left, right));
                        }
                    }
                }
                if let Some((_, left, right)) = best {
                    let p = Posting {
                        title: tf_title.get(term.as_str()).copied().unwrap_or(0),
                        meta: tf_meta.get(term.as_str()).copied().unwrap_or(0),
                        headings: tf_head.get(term.as_str()).copied().unwrap_or(0),
                        body: tf_body.get(term.as_str()).copied().unwrap_or(0),
                    };
                    for part in [&left, &right] {
                        let entry = self.postings.entry(part.clone()).or_default();
                        if let Some(existing) = entry.iter_mut().find(|(id, _)| *id == doc_id) {
                            existing.1.title += p.title;
                            existing.1.meta += p.meta;
                            existing.1.headings += p.headings;
                            existing.1.body += p.body;
                        } else {
                            entry.push((doc_id, p));
                        }
                    }
                }
            }

            // Semantic char n-gram layer.
            let body_prefix: String = doc.body.chars().take(1200).collect();
            let g = char_grams(&format!(
                "{} {} {} {}",
                doc.title, doc.headings, doc.meta_desc, body_prefix
            ));
            for gram in g.keys() {
                *self.gram_df.entry(gram.clone()).or_insert(0) += 1;
                self.gram_postings.entry(gram.clone()).or_default().push(pos);
            }
            let n_docs = (pos + 1) as f64;
            let norm: f64 = g
                .iter()
                .map(|(gram, tf)| {
                    let df = self.gram_df.get(gram).copied().unwrap_or(1) as f64;
                    let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln();
                    let v = (*tf as f64) * idf;
                    v * v
                })
                .sum::<f64>()
                .sqrt();
            self.gram_tf.push(g);
            self.gram_norms.push(norm);

            // Title surface phrases (prefix completion).
            let words = surface_words(&doc.title);
            for n in 1..=3usize {
                for win in words.windows(n) {
                    *new_phrase_counts.entry(win.join(" ")).or_insert(0) += 1;
                }
            }

            // Precomputed lead sentences for passage scoring / snippets.
            let body_lead: String = doc.body.chars().take(4000).collect();
            let sents: Vec<Vec<String>> = sentence_ranges(&body_lead)
                .into_iter()
                .map(|(s, e)| tokenize(&body_lead[s..e]))
                .collect();
            self.sentences.push(sents);

            // Tokenized title (exact title-phrase checks).
            self.title_tokens.push(tokenize(&doc.title));

            // Host-label navigational index.
            let host = canon_domain(&doc.domain);
            let mut labels: Vec<String> = Vec::new();
            for label in host.split(|c| c == '.' || c == '-') {
                if label.is_empty() {
                    continue;
                }
                labels.push(label.to_string());
                for tok in tokenize(label) {
                    labels.push(tok);
                }
            }
            labels.sort();
            labels.dedup();
            for l in &labels {
                self.host_postings.entry(l.clone()).or_default().push(pos);
            }
            self.host_labels.push(labels);

            self.domain_topics.push(doc_domain_topic(&doc, &self.lexicon));
            self.quality.push(doc_quality(&doc));
            self.published_days.push(parse_date_days(&doc.published_at));
            self.low_value.push(is_low_value_doc(&doc));
            self.pos_by_id.insert(doc_id, pos);
            self.docs.push(doc);
            added_ids.push(doc_id);
        }

        if added_ids.is_empty() {
            return added_ids;
        }
        for (phrase, count) in new_phrase_counts {
            match self
                .title_phrases
                .binary_search_by(|(k, _)| k.as_str().cmp(phrase.as_str()))
            {
                Ok(i) => self.title_phrases[i].1 += count,
                Err(i) => self.title_phrases.insert(i, (phrase, count)),
            }
        }
        let n = self.docs.len().max(1) as f64;
        let mut totals = (0usize, 0usize, 0usize, 0usize);
        for l in &self.field_lens {
            totals.0 += l.0;
            totals.1 += l.1;
            totals.2 += l.2;
            totals.3 += l.3;
        }
        self.avg_field_lens = (
            totals.0 as f64 / n,
            totals.1 as f64 / n,
            totals.2 as f64 / n,
            totals.3 as f64 / n,
        );
        // Recomputing authority for the whole corpus parses every persisted
        // outlink (~1.7M URLs at 30k docs) while holding the index write
        // lock, which stalled `/health` and searches for tens of seconds on
        // every rescue append. Compute values for the appended slice only;
        // existing docs keep their authority until the next full rebuild.
        let new_authority = compute_authority(&self.docs[old_len..]);
        self.authority.extend(new_authority);
        added_ids
    }

    /// The learned vocabulary/association model for this index snapshot.
    pub fn learned_model(&self) -> &LearnModel {
        &self.learned
    }

    /// Current bilingual lexicon (seed + auto-grown runtime overlay).
    pub fn lexicon(&self) -> &Lexicon {
        &self.lexicon
    }

    /// Swap in a freshly grown lexicon without rebuilding postings.
    pub fn set_lexicon(&mut self, lexicon: Lexicon) {
        self.lexicon = lexicon;
    }

    /// Learned related terms for a word (for API / diagnostics).
    pub fn learned_related(&self, term: &str) -> Vec<(String, f64)> {
        self.learned.edges.get(term).cloned().unwrap_or_default()
    }

    pub fn vocabulary_len(&self) -> usize {
        self.learned.vocab_len()
    }

    pub fn learned_edge_count(&self) -> usize {
        self.learned.edge_count()
    }

    /// Char n-gram cosine similarity between a query text and each candidate
    /// doc (candidates come from gram postings). This is the fuzzy/semantic
    /// recall layer: misspellings, morphology, and unseen word forms still
    /// match by shared character sequences.
    pub fn semantic_scores(&self, query_text: &str) -> HashMap<usize, f64> {
        let qgrams = char_grams(query_text);
        if qgrams.is_empty() || self.docs.is_empty() {
            return HashMap::new();
        }
        let n_docs = self.docs.len() as f64;
        let idf = |g: &str| -> f64 {
            let df = self.gram_df.get(g).copied().unwrap_or(0) as f64;
            if df == 0.0 { 0.0 } else { ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln() }
        };
        let qnorm: f64 = qgrams
            .iter()
            .map(|(g, tf)| {
                let v = (*tf as f64) * idf(g);
                v * v
            })
            .sum::<f64>()
            .sqrt();
        if qnorm == 0.0 {
            return HashMap::new();
        }
        let mut candidates: HashSet<usize> = HashSet::new();
        for g in qgrams.keys() {
            if let Some(list) = self.gram_postings.get(g) {
                candidates.extend(list.iter().copied());
            }
        }
        let mut out = HashMap::new();
        for pos in candidates {
            if self.gram_norms[pos] == 0.0 {
                continue;
            }
            let mut dot = 0.0;
            for (g, qtf) in &qgrams {
                if let Some(dtf) = self.gram_tf[pos].get(g) {
                    let w = idf(g);
                    dot += (*qtf as f64) * (*dtf as f64) * w * w;
                }
            }
            let cos = dot / (qnorm * self.gram_norms[pos]);
            if cos > 0.05 {
                out.insert(pos, cos);
            }
        }
        out
    }

    pub fn docs(&self) -> &[Doc] {
        &self.docs
    }
    /// Mutable access to the stored documents (used to persist AI/classifier
    /// Safe Search tags without rebuilding the whole index).
    pub fn docs_mut(&mut self) -> &mut [Doc] {
        &mut self.docs
    }
    pub fn len(&self) -> usize {
        self.docs.len()
    }
    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    fn bm25_field(tf: u32, len: usize, avg: f64) -> f64 {
        if tf == 0 {
            return 0.0;
        }
        let tf = tf as f64;
        let avg = if avg == 0.0 { 1.0 } else { avg };
        tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * (len as f64) / avg))
    }

    /// Give every document its full `limit` only when fewer domains exist;
    /// otherwise cap each domain at `max_per_domain` and append leftovers in
    /// score order. Site-filtered queries bypass this.
    fn diversify_hits(
        &self,
        hits: Vec<(usize, f64)>,
        limit: usize,
        max_per_domain: usize,
    ) -> Vec<(usize, f64)> {
        let mut out: Vec<(usize, f64)> = Vec::with_capacity(hits.len());
        let mut deferred: Vec<(usize, f64)> = Vec::new();
        let mut per_domain: HashMap<&str, usize> = HashMap::new();
        for (pos, score) in hits {
            let dom = self.docs[pos].domain.as_str();
            let c = per_domain.entry(dom).or_insert(0);
            if *c < max_per_domain {
                *c += 1;
                out.push((pos, score));
            } else {
                deferred.push((pos, score));
            }
        }
        out.extend(deferred);
        out.truncate(limit);
        out
    }

    /// Smallest token window in the doc containing all query terms (in any
    /// order), converted to a bonus: tightly co-occurring terms get up to
    /// `3 × avg_idf`; distant matches decay as `terms / span`.
    fn proximity_bonus(&self, pos: usize, terms: &[String], avg_idf: f64) -> f64 {
        let Some(toks) = self.doc_tokens.get(pos) else { return 0.0 };
        let need = terms.len();
        if need < 2 || toks.len() < need {
            return 0.0;
        }
        let mut ids: HashMap<&str, usize> = HashMap::new();
        for (i, t) in terms.iter().enumerate() {
            ids.entry(t.as_str()).or_insert(i);
        }
        let mut counts = vec![0usize; need];
        let mut have = 0usize;
        let mut left = 0usize;
        let mut best_span: Option<usize> = None;
        for right in 0..toks.len() {
            if let Some(&ti) = ids.get(toks[right].as_str()) {
                if counts[ti] == 0 {
                    have += 1;
                }
                counts[ti] += 1;
                while have == need {
                    let span = right - left + 1;
                    if best_span.map_or(true, |b| span < b) {
                        best_span = Some(span);
                    }
                    if let Some(&li) = ids.get(toks[left].as_str()) {
                        counts[li] -= 1;
                        if counts[li] == 0 {
                            have -= 1;
                        }
                    }
                    left += 1;
                }
            }
        }
        match best_span {
            Some(span) => 3.0 * avg_idf * (need as f64 / span as f64),
            None => 0.0,
        }
    }

    /// RM3 pseudo-relevance feedback (Lavrenko & Croft; standard in
    /// Lucene/Anserini/Indri): estimate a weighted term distribution from the
    /// top-ranked docs (title tokens up-weighted) and add soft scores for the
    /// most informative expansion terms to docs already in the candidate set.
    /// It never introduces new documents, so it refines ranking without
    /// drifting off-topic.
    fn rm3_additions(
        &self,
        scores: &HashMap<usize, f64>,
        query_terms: &[String],
        _idf_map: &HashMap<String, f64>,
    ) -> Vec<(usize, f64)> {
        if scores.len() < 3 || query_terms.len() < 2 || query_terms.len() > 6 {
            return Vec::new();
        }
        let mut ranked: Vec<(usize, f64)> = scores.iter().map(|(&p, &s)| (p, s)).collect();
        ranked.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        ranked.truncate(10);
        let max_score = ranked.first().map(|x| x.1).unwrap_or(1.0).max(1e-6);
        let weights: Vec<(usize, f64)> = ranked
            .iter()
            .map(|&(p, s)| (p, ((s / max_score) * 2.0).exp()))
            .collect();
        let sum_w: f64 = weights.iter().map(|x| x.1).sum::<f64>().max(1e-9);
        let qset: HashSet<&str> = query_terms.iter().map(|s| s.as_str()).collect();
        let n_docs = self.docs.len() as f64;
        let mut term_w: HashMap<String, f64> = HashMap::new();
        for &(pos, w) in &weights {
            let norm_w = w / sum_w;
            let mut counts: HashMap<&str, f64> = HashMap::new();
            for t in &self.title_tokens[pos] {
                *counts.entry(t.as_str()).or_insert(0.0) += 1.0;
            }
            for t in &self.doc_tokens[pos] {
                *counts.entry(t.as_str()).or_insert(0.0) += 0.2;
            }
            let total: f64 = counts.values().sum();
            if total <= 0.0 {
                continue;
            }
            for (t, c) in counts {
                if qset.contains(t)
                    || is_stopword(t)
                    || is_intent_word(t)
                    || t.chars().count() < 3
                    || t.chars().all(|c| c.is_numeric())
                {
                    continue;
                }
                *term_w.entry(t.to_string()).or_insert(0.0) += norm_w * (c / total);
            }
        }
        let mut fb: Vec<(String, f64)> = term_w
            .into_iter()
            .filter_map(|(t, w)| {
                let list = self.postings.get(&t)?;
                let df = list.len() as f64;
                // Very common terms (hub/chrome vocabulary) add no topical
                // signal and swamp the expansion.
                if df > n_docs * 0.30 {
                    return None;
                }
                let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln();
                Some((t, w * idf))
            })
            .collect();
        fb.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        fb.truncate(8);
        let total_fb: f64 = fb.iter().map(|x| x.1).sum();
        if total_fb <= 0.0 {
            return Vec::new();
        }
        let lambda = 0.55f64;
        let mut adds: HashMap<usize, f64> = HashMap::new();
        for (t, fw) in fb {
            let Some(list) = self.postings.get(&t) else { continue };
            let df = list.len() as f64;
            let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln();
            let w = lambda * (fw / total_fb) * idf;
            for &(doc_id, p) in list {
                let Some(&pos) = self.pos_by_id.get(&doc_id) else { continue };
                if !scores.contains_key(&pos) {
                    continue;
                }
                let (lt, lm, lh, lb) = self.field_lens[pos];
                let field = W_TITLE * Self::bm25_field(p.title, lt, self.avg_field_lens.0)
                    + W_META * Self::bm25_field(p.meta, lm, self.avg_field_lens.1)
                    + W_HEADINGS * Self::bm25_field(p.headings, lh, self.avg_field_lens.2)
                    + W_BODY * Self::bm25_field(p.body, lb, self.avg_field_lens.3);
                *adds.entry(pos).or_insert(0.0) += w * field;
            }
        }
        adds.into_iter().collect()
    }

    /// Search. Supports operators anywhere in the query:
    /// `site:domain` filter, `"exact phrase"`, `-excluded`, `intitle:term`.
    /// AND semantics with ranked-OR fallback (coverage-ordered) instead of
    /// zero results. Returns (doc_index, score) sorted by score desc.
    ///
    /// Ranking layers beyond BM25F/semantics: title-coverage bonus, term
    /// proximity bonus (tight co-occurrence in one passage), passage bonus,
    /// and a light domain-diversity pass (max 2 per domain near the top of
    /// non-site queries; leftover slots fill in score order).
    pub fn search(&self, raw_query: &str, limit: usize) -> Vec<(usize, f64)> {
        self.search_safe(raw_query, limit, false)
    }

    /// Search with Safe Search filtering. When `safe_search` is true, every
    /// document tagged `unsafe` (see `safe_search`) is excluded from the
    /// candidate set itself, so unsafe pages can never consume result slots.
    pub fn search_safe(
        &self,
        raw_query: &str,
        limit: usize,
        safe_search: bool,
    ) -> Vec<(usize, f64)> {
        let parsed = parse_query(raw_query);
        let filter = parsed.site.clone();
        // Ordinary terms (long-query stopwords dropped), phrase tokens and
        // `intitle:` terms — exactly what scoring, passages and highlights use.
        let mut terms = scoring_terms(&parsed);
        // Persian compounds are often written joined («جاوااسکریپت»,
        // «یادگیریماشین») while the corpus writes them spaced. When the
        // joined form is not indexed, split it into two known vocabulary
        // tokens, but keep the original term (so lexicon translations such
        // as پایتون→python still work) and require the parts to appear
        // contiguously in the document. Without the phrase requirement any
        // unrelated page containing both pieces (پای + تون) would match.
        let mut split_aliases: Vec<(usize, String, String)> = Vec::new();
        let mut required_phrases = parsed.phrases.clone();
        for (ci, t) in terms.iter().enumerate() {
            if self.postings.contains_key(t) {
                continue;
            }
            let is_persian = t.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
            let chars: Vec<char> = t.chars().collect();
            // Only Persian-script compounds are split; splitting Latin brand
            // names (alibaba -> ali + baba) destroys host matching.
            if !(is_persian && chars.len() >= 6) {
                continue;
            }
            // A cross-script lexicon translation (e.g. پایتون -> python) is
            // more reliable than splitting into accidental vocabulary pieces.
            let has_lex_variant = self.lexicon.expansions(t).iter().any(|syn| {
                let parts = tokenize(syn);
                if parts.is_empty() {
                    self.postings.contains_key(syn)
                } else {
                    parts.iter().all(|p| self.postings.contains_key(p))
                }
            });
            if has_lex_variant {
                continue;
            }
            for cut in 3..=chars.len().saturating_sub(3) {
                let left: String = chars[..cut].iter().collect();
                let right: String = chars[cut..].iter().collect();
                if left.chars().count() < 3 || right.chars().count() < 3 {
                    continue;
                }
                if self.postings.contains_key(&left) && self.postings.contains_key(&right) {
                    split_aliases.push((ci, left.clone(), right.clone()));
                    required_phrases.push(vec![left, right]);
                    break;
                }
            }
        }

        // `-term` exclusion and `intitle:` sets, as doc positions.
        let mut excluded: HashSet<usize> = HashSet::new();
        for t in &parsed.excluded {
            if let Some(list) = self.postings.get(t) {
                for (doc_id, _) in list {
                    if let Some(&pos) = self.pos_by_id.get(doc_id) {
                        excluded.insert(pos);
                    }
                }
            }
        }
        let intitle_allowed: Option<HashSet<usize>> = if parsed.intitle.is_empty() {
            None
        } else {
            let mut acc: Option<HashSet<usize>> = None;
            for t in &parsed.intitle {
                let mut set = HashSet::new();
                if let Some(list) = self.postings.get(t) {
                    for (doc_id, p) in list {
                        if p.title > 0 {
                            if let Some(&pos) = self.pos_by_id.get(doc_id) {
                                set.insert(pos);
                            }
                        }
                    }
                }
                acc = Some(match acc {
                    None => set,
                    Some(a) => a.intersection(&set).copied().collect(),
                });
            }
            acc
        };
        let allowed = |pos: usize| -> bool {
            !excluded.contains(&pos)
                && !(safe_search && self.docs.get(pos).map_or(false, |d| d.unsafe_flag))
                && !self.low_value.get(pos).copied().unwrap_or(true)
                && intitle_allowed.as_ref().map_or(true, |s| s.contains(&pos))
                && parsed
                    .topic
                    .as_ref()
                    .map_or(true, |t| self.domain_topics[pos] == t.trim())
                && doc_matches_query_filters(&self.docs[pos], &parsed)
        };

        if terms.is_empty() {
            // Bare `site:example.com` (optionally with operators) -> that domain's docs.
            if let Some(dom) = &filter {
                return self
                    .docs
                    .iter()
                    .enumerate()
                    .filter(|(pos, d)| {
                        host_matches(dom, &d.domain)
                            && allowed(*pos)
                            && self.matches_phrases_at(*pos, &parsed.phrases)
                    })
                    .take(limit)
                    .map(|(i, _)| (i, 0.0))
                    .collect();
            }
            return Vec::new();
        }

        let n_docs = self.docs.len() as f64;
        let full = terms.len();
        // Intent must be read from the raw query (including question words
        // like چیست/چطور that scoring_terms drops); otherwise «پایتون چیست»
        // looks like a single-word navigational query and misses definitional
        // ranking signals.
        let raw_intel = query_intel::detect_intent(if parsed.terms.is_empty() {
            &terms
        } else {
            &parsed.terms
        });
        let mut scores: HashMap<usize, f64> = HashMap::new();
        // Bitmask of query concepts matched per doc (concept = original term
        // or one of its semantic synonyms), plus field-level masks.
        let mut covered: HashMap<usize, u128> = HashMap::new();
        let mut title_cov: HashMap<usize, u128> = HashMap::new();
        let mut primary_cov: HashMap<usize, u128> = HashMap::new();
        let mut idf_map: HashMap<String, f64> = HashMap::new();

        // Weighted variants: originals at 1.0; curated synonyms at 0.6;
        // automatically learned associations at 0.38 × strength. Only curated
        // variants count toward concept coverage (learned edges are soft
        // relevance signals, never a substitute for the subject term).
        // Keys strip ZWNJ so joined-indexed forms («نرم‌افزار» -> «نرمافزار»)
        // resolve to the same posting key the tokenizer emits.
        let mut weighted: Vec<(String, f64, Vec<usize>, bool)> = Vec::new();
        let add_variant = |w: &mut Vec<(String, f64, Vec<usize>, bool)>,
                           term: &str,
                           weight: f64,
                           ci: usize,
                           counts: bool| {
            let key: String = term.chars().filter(|&c| c != '\u{200C}').collect();
            if key.is_empty() {
                return;
            }
            if let Some(e) = w.iter_mut().find(|(t, _, _, _)| t == &key) {
                if !e.2.contains(&ci) {
                    e.2.push(ci);
                }
                e.3 |= counts;
                if counts && weight > e.1 {
                    e.1 = weight;
                }
            } else {
                w.push((key, weight, vec![ci], counts));
            }
        };
        for (i, t) in terms.iter().enumerate() {
            add_variant(&mut weighted, t, 1.0, i, true);
        }
        // Split-compound aliases share the original term's concept bit and
        // are enforced by the phrase filter below.
        for (i, left, right) in &split_aliases {
            add_variant(&mut weighted, left, 0.85, *i, true);
            add_variant(&mut weighted, right, 0.85, *i, true);
        }
        for (i, t) in terms.iter().enumerate() {
            // Curated + auto-grown lexicon variants (same language synonyms
            // and cross-language translations). Multi-word translations are
            // split into their tokens so they match the token index.
            // Same-script synonyms are soft boosts: they help ranking but
            // must not satisfy subject coverage on their own (otherwise
            // «یادگیری ماشین» would drift to «آموزش خودرو» via synonyms
            // آموزش/یادگیری + خودرو/ماشین). Cross-script translations still
            // count as coverage, since the indexed page may use the other
            // language for the same concept.
            let term_fa = t.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
            for syn in self.lexicon.expansions(t) {
                let syn_fa = syn.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
                let counts = term_fa != syn_fa;
                let parts = tokenize(&syn);
                if parts.is_empty() {
                    add_variant(&mut weighted, &syn, 0.6, i, counts);
                } else {
                    for part in parts {
                        add_variant(&mut weighted, &part, 0.6, i, counts);
                    }
                }
            }
            // Lexicon semantic neighbours are soft only (never coverage).
            for related in self.lexicon.related(t) {
                for part in tokenize(&related) {
                    if !terms.iter().any(|x| x == &part) {
                        add_variant(&mut weighted, &part, 0.24, i, false);
                    }
                }
            }
            if let Some(rel) = self.learned.edges.get(t) {
                for (related, strength) in rel {
                    let w = 0.38 * strength;
                    if w > 0.04 && !terms.iter().any(|x| x == related) {
                        add_variant(&mut weighted, related, w, i, false);
                    }
                }
            }
        }

        for (term, weight, concepts, counts) in &weighted {
            let Some(list) = self.postings.get(term) else { continue };
            let df = list.len() as f64;
            let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln();
            if terms.iter().any(|t| t == term)
                || split_aliases
                    .iter()
                    .any(|(_, l, r)| l == term || r == term)
            {
                idf_map.insert(term.clone(), idf);
            }
            let concept_mask: u128 = concepts
                .iter()
                .fold(0u128, |m, &i| m | if i < 128 { 1u128 << i } else { 0 });
            for &(doc_id, p) in list {
                let Some(&idx) = self.pos_by_id.get(&doc_id) else { continue };
                if !allowed(idx) {
                    continue;
                }
                let doc = &self.docs[idx];
                if let Some(dom) = &filter {
                    if !host_matches(dom, &doc.domain) {
                        continue;
                    }
                }
                let (lt, lm, lh, lb) = self.field_lens[idx];
                let s = weight
                    * idf
                    * (W_TITLE * Self::bm25_field(p.title, lt, self.avg_field_lens.0)
                        + W_META * Self::bm25_field(p.meta, lm, self.avg_field_lens.1)
                        + W_HEADINGS * Self::bm25_field(p.headings, lh, self.avg_field_lens.2)
                        + W_BODY * Self::bm25_field(p.body, lb, self.avg_field_lens.3));
                *scores.entry(idx).or_insert(0.0) += s;
                if *counts {
                    *covered.entry(idx).or_insert(0) |= concept_mask;
                    if p.title > 0 {
                        *title_cov.entry(idx).or_insert(0) |= concept_mask;
                    }
                    if p.title > 0 || p.meta > 0 || p.headings > 0 {
                        *primary_cov.entry(idx).or_insert(0) |= concept_mask;
                    }
                }
            }
        }

        // Navigational / brand layer: query terms matching the site's own
        // host labels (`digiato`, `uca`, `donya e eqtesad`) are strong
        // identity signals even when the domain token is absent from the
        // page text. A match also satisfies concept coverage so brand
        // queries don't get filtered out by the subject-coverage pass.
        for (ci, term) in terms.iter().enumerate() {
            let Some(list) = self.host_postings.get(term) else { continue };
            let df = list.len().max(1) as f64;
            let host_idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln().max(0.5);
            let bit: u128 = if ci < 128 { 1u128 << ci } else { 0 };
            for &pos in list {
                if !allowed(pos) {
                    continue;
                }
                if let Some(dom) = &filter {
                    if !host_matches(dom, &self.docs[pos].domain) {
                        continue;
                    }
                }
                let exact_label = self.host_labels[pos].iter().any(|l| l == term);
                let host = canon_domain(&self.docs[pos].domain);
                let left_label = host.split('.').next().unwrap_or("");
                // Public-suffix tokens (`gov`, `ac`, `com`, `ir` …) match
                // thousands of hosts and say nothing about site identity, so
                // a suffix-only hit is a weak signal; the leftmost label
                // (`gov.kr.ir`, `uca.ac.ir`, `blog.faradars.org`) is the
                // site/subdomain name and gets the strong navigational bonus.
                let suffix_only = !exact_label
                    || (exact_label
                        && left_label != term
                        && matches!(
                            term.as_str(),
                            "ir" | "gov" | "ac" | "com" | "org" | "net" | "co" | "edu"
                                | "sch" | "id" | "msrt" | "behdasht"
                        ));
                let mut bonus = if suffix_only && exact_label {
                    // A suffix token still proves the host is in that family
                    // (e.g. all *.gov.ir), but stays far below identity hits.
                    1.5 * host_idf
                } else {
                    9.0 * host_idf
                };
                if exact_label && !suffix_only {
                    bonus *= 1.35;
                }
                if exact_label && left_label == term {
                    bonus += 4.0 * host_idf;
                }
                *scores.entry(pos).or_insert(0.0) += bonus;
                *covered.entry(pos).or_insert(0) |= bit;
                *primary_cov.entry(pos).or_insert(0) |= bit;
                *title_cov.entry(pos).or_insert(0) |= bit;
            }
        }

        // Semantic layer: char n-gram cosine can recall docs with zero exact
        // term overlap (misspellings, unseen morphology).
        let semantic_query = terms.join(" ");
        for (pos, cos) in self.semantic_scores(&semantic_query) {
            if !allowed(pos) {
                continue;
            }
            if let Some(dom) = &filter {
                if !host_matches(dom, &self.docs[pos].domain) {
                    continue;
                }
            }
            *scores.entry(pos).or_insert(0.0) += 15.0 * cos;
        }

        // Quoted and split-compound phrases are required, not merely
        // contributing terms.
        if !required_phrases.is_empty() {
            scores.retain(|&pos, _| self.matches_phrases_at(pos, &required_phrases));
            covered.retain(|&pos, _| scores.contains_key(&pos));
            title_cov.retain(|&pos, _| scores.contains_key(&pos));
            primary_cov.retain(|&pos, _| scores.contains_key(&pos));
        }

        // Intent-aware coverage: for short queries, a document must match
        // every *subject* term (via exact term or a semantic synonym). Words
        // like دانلود/خرید/آموزش/ارزان express intent and are optional for
        // filtering but still boost ranking. If no doc covers all subjects,
        // fall back to ranked OR recall instead of returning nothing.
        let all_mask: u128 = if full >= 128 {
            u128::MAX
        } else {
            (1u128 << full) - 1
        };
        let soft_mask: u128 = terms
            .iter()
            .enumerate()
            .fold(0u128, |m, (i, t)| if is_intent_word(t) { m | (1u128 << i) } else { m });
        let mut subject_mask = if full > 6 { 0 } else { all_mask & !soft_mask };
        if full <= 6 && subject_mask == 0 {
            subject_mask = all_mask;
        }
        if subject_mask != 0 {
            let pre_filter_scores = scores.clone();
            let subject_bits = subject_mask.count_ones().max(1) as f64;
            let coverage_ratio = |pos: usize| -> f64 {
                (covered.get(&pos).copied().unwrap_or(0) & subject_mask).count_ones() as f64
                    / subject_bits
            };
            let keep: HashSet<usize> = scores
                .keys()
                .filter(|pos| {
                    (covered.get(pos).copied().unwrap_or(0) & subject_mask) == subject_mask
                })
                .copied()
                .collect();
            if !keep.is_empty() {
                // Soft-AND (Google/Bing-style coverage relaxation): when a
                // strict all-subject AND leaves fewer than 3 candidates on a
                // multi-subject query, keep the full matches on top and add
                // partial matches with a coverage-ratio penalty instead of
                // returning a near-empty result page.
                if keep.len() < 3 && full >= 2 && subject_mask.count_ones() >= 2 {
                    let mut adjusted: HashMap<usize, f64> = HashMap::new();
                    for (&pos, &sc) in scores.iter() {
                        let r = coverage_ratio(pos);
                        if keep.contains(&pos) {
                            adjusted.insert(pos, sc);
                        } else if r > 0.0 {
                            adjusted.insert(pos, sc * (0.16 + 0.36 * r));
                        }
                    }
                    scores = adjusted;
                } else {
                    scores.retain(|pos, _| keep.contains(pos));
                }
                // Single-term queries get the same title preference: a page
                // titled for the query is almost always the better answer
                // than an encyclopedia article that merely mentions the word
                // in its body (e.g. «ماینکرفت» should not return every page
                // that happens to mention Minecraft). Host-label matches
                // (brand/navigational) already count as title coverage. Even
                // a single titled brand page (e.g. «مایکت» -> myket.ir) wins
                // over footer mentions of the brand on unrelated sites.
                if full == 1 && filter.is_none() && scores.len() > 1 {
                    let title_keep: HashSet<usize> = scores
                        .keys()
                        .filter(|pos| {
                            (title_cov.get(pos).copied().unwrap_or(0) & subject_mask)
                                == subject_mask
                        })
                        .copied()
                        .collect();
                    if !title_keep.is_empty() {
                        scores.retain(|pos, _| title_keep.contains(pos));
                    } else {
                        // No title/host match: fall back to pages that name
                        // the term in meta/headings instead of body-only
                        // mentions, when such fields exist.
                        let primary_keep: HashSet<usize> = scores
                            .keys()
                            .filter(|pos| {
                                (primary_cov.get(pos).copied().unwrap_or(0) & subject_mask)
                                    == subject_mask
                            })
                            .copied()
                            .collect();
                        if !primary_keep.is_empty() {
                            scores.retain(|pos, _| primary_keep.contains(pos));
                        }
                    }
                }
                // For multi-term queries prefer docs whose title, meta
                // description or headings mention the subject concepts; this
                // strips homepages that only contain the words buried in
                // shared footer/navigation boilerplate. Only apply when the
                // primary-field set is broad enough (>=2 docs and not a tiny
                // result set) so small corpora/tests don't collapse.
                if (2..=6).contains(&full) && scores.len() > 3 {
                    let primary_keep: HashSet<usize> = scores
                        .keys()
                        .filter(|pos| {
                            (primary_cov.get(pos).copied().unwrap_or(0) & subject_mask)
                                == subject_mask
                        })
                        .copied()
                        .collect();
                    if primary_keep.len() >= 2 {
                        scores.retain(|pos, _| primary_keep.contains(pos));
                    }
                }
            } else {
                // No document covers every subject concept (misspelling or a
                // term absent from the corpus): keep the richer OR/semantic
                // candidate set; exact-term scores still rank matches on top.
                scores = pre_filter_scores;
            }
        }

        // Field-level quality boosts for multi-term queries (2–6 terms):
        // concept coverage in title / meta+headings, with subject terms
        // weighted above intent words and an extra step for a full-title
        // concept match; plus the tightest exact-term proximity window.
        let avg_idf = if full == 0 {
            0.0
        } else {
            terms
                .iter()
                .map(|t| idf_map.get(t).copied().unwrap_or(0.5))
                .sum::<f64>()
                / full as f64
        };
        if (2..=6).contains(&full) {
            // Adjacent-term phrase bonus: consecutive query terms that occur
            // contiguously (e.g. «یادگیری ماشین» vs scattered «یادگیری … ماشین»
            // on car pages) are a strong topical signal, especially in titles.
            let adjacent: Vec<Vec<String>> = terms
                .windows(2)
                .filter(|w| {
                    self.postings.contains_key(&w[0]) && self.postings.contains_key(&w[1])
                })
                .map(|w| vec![w[0].clone(), w[1].clone()])
                .collect();
            if !adjacent.is_empty() {
                let phrase_stats: Vec<(usize, usize)> = scores
                    .keys()
                    .map(|pos| {
                        let toks = self
                            .doc_tokens
                            .get(*pos)
                            .map(|v| v.as_slice())
                            .unwrap_or(&[]);
                        let mut hits = 0usize;
                        let mut occ = 0usize;
                        for p in &adjacent {
                            let n = if toks.len() >= p.len() {
                                toks.windows(p.len()).filter(|w| *w == p.as_slice()).count()
                            } else {
                                0
                            };
                            if n > 0 {
                                hits += 1;
                                occ += n;
                            }
                        }
                        (hits, occ)
                    })
                    .collect();
                let phrase_map: HashMap<usize, usize> =
                    scores.keys().copied().zip(phrase_stats.iter().map(|x| x.0)).collect();
                let occ_map: HashMap<usize, usize> =
                    scores.keys().copied().zip(phrase_stats.iter().map(|x| x.1)).collect();
                let title_phrase: HashMap<usize, bool> = scores
                    .keys()
                    .map(|pos| {
                        let hit = self.title_tokens.get(*pos).is_some_and(|tt| {
                            adjacent.iter().any(|p| {
                                tt.len() >= p.len()
                                    && tt.windows(p.len()).any(|w| w == p.as_slice())
                            })
                        });
                        (*pos, hit)
                    })
                    .collect();
                for (pos, score) in scores.iter_mut() {
                    let n = phrase_map.get(pos).copied().unwrap_or(0) as f64;
                    if n > 0.0 {
                        *score += 4.5 * avg_idf * n;
                    }
                    // Sequential Dependence Model (Metzler & Croft): saturate
                    // ordered-bigram frequency instead of a flat match.
                    let occ = occ_map.get(pos).copied().unwrap_or(0) as f64;
                    if occ > 0.0 {
                        *score += 2.5 * avg_idf * (occ / (occ + 1.0));
                    }
                    if title_phrase.get(pos).copied().unwrap_or(false) {
                        *score += 6.0 * avg_idf;
                    }
                }
            }
            let subject_bits = subject_mask.count_ones().max(1) as f64;
            let all_bits = full as f64;
            for (pos, score) in scores.iter_mut() {
                let tmask = title_cov.get(pos).copied().unwrap_or(0);
                let pmask = primary_cov.get(pos).copied().unwrap_or(0);
                let ratio = (tmask & all_mask).count_ones() as f64 / all_bits;
                let primary_ratio = (pmask & all_mask).count_ones() as f64 / all_bits;
                let subj_ratio = (tmask & subject_mask).count_ones() as f64 / subject_bits;
                let subj_primary = (pmask & subject_mask).count_ones() as f64 / subject_bits;
                let full_title = if (tmask & all_mask) == all_mask { 3.0 } else { 0.0 };
                *score += ((1.5 * ratio + 1.0 * subj_ratio + 0.75 * primary_ratio + 0.5 * subj_primary)
                    + full_title)
                    * avg_idf;
                // Exact title phrase (query terms appear contiguously in the
                // title, in query order): the strongest on-page relevance
                // signal for a 2–6 term query.
                let tt = &self.title_tokens[*pos];
                if tt.len() >= terms.len()
                    && tt.windows(terms.len()).any(|w| w == terms.as_slice())
                {
                    *score += 5.0 * avg_idf;
                    if tt.len() == terms.len() {
                        *score += 3.0 * avg_idf;
                    }
                }
                *score += self.proximity_bonus(*pos, &terms, avg_idf);
            }
        }
        // Single-term title identity boost (short queries like «ویندوز»):
        // reward docs whose title actually starts with / equals the term.
        if full == 1 {
            let idf = avg_idf.max(0.5);
            let term = &terms[0];
            for (pos, score) in scores.iter_mut() {
                let tt = &self.title_tokens[*pos];
                if tt.iter().any(|x| x == term) {
                    *score += 1.0 * idf;
                    if tt.len() == 1 {
                        *score += 2.5 * idf;
                    }
                }
            }
        }
        // RM3 pseudo-relevance feedback on the initial candidate ranking.
        if filter.is_none() && (2..=6).contains(&full) {
            let adds = self.rm3_additions(&scores, &terms, &idf_map);
            for (pos, a) in adds {
                *scores.entry(pos).or_insert(0.0) += a;
            }
        }

        // Passage bonus: docs whose best single sentence concentrates the
        // query terms (long questions match passages, not whole documents).
        let term_set: HashSet<&String> = terms.iter().collect();
        for (pos, score) in scores.iter_mut() {
            let mut best = 0.0f64;
            for toks in &self.sentences[*pos] {
                if toks.is_empty() {
                    continue;
                }
                let distinct: HashSet<&String> =
                    toks.iter().filter(|t| term_set.contains(t)).collect();
                let idf_sum: f64 = distinct
                    .iter()
                    .map(|t| idf_map.get(t.as_str()).copied().unwrap_or(0.5))
                    .sum();
                let v = idf_sum / (toks.len() as f64).sqrt();
                if v > best {
                    best = v;
                }
            }
            *score += 1.5 * best;
        }

        // Authority tie-breaker from the inbound-domain link graph (computed
        // from persisted outlinks). Zero for docs no other indexed domain
        // links to, so it only nudges already-relevant results.
        for (pos, score) in scores.iter_mut() {
            let a = self.authority.get(*pos).copied().unwrap_or(0.0);
            if a > 0.0 {
                *score += 0.04 * a * avg_idf.max(0.5);
            }
        }

        // Quality prior: tiny universal tie-breaker favoring complete pages
        // (real title/meta/headings + substantive body) over thin/empty ones.
        for (pos, score) in scores.iter_mut() {
            let q = self.quality.get(*pos).copied().unwrap_or(0.0);
            if q > 0.0 {
                *score += 0.025 * q * avg_idf.max(0.5);
            }
        }

        // Topic prior: when the query maps to a known topic (from the
        // bilingual lexicon), pages whose domain topic agrees get a gentle
        // boost. Kept small so it can never override lexical relevance.
        let query_topic = query_intel::infer_topic(&terms, &self.lexicon).0;
        if !query_topic.is_empty() {
            for (pos, score) in scores.iter_mut() {
                if self.domain_topics.get(*pos).map(|t| t == &query_topic).unwrap_or(false) {
                    *score += 0.18 * avg_idf.max(0.5);
                }
            }
        }
        // Transactional/download and how-to intent: pages that actually
        // expose price/download/tutorial affordances (especially in the
        // title/headings/URL) beat pages that merely mention the words.
        if matches!(raw_intel, query_intel::Intent::Transactional | query_intel::Intent::HowTo) {
            let unit = avg_idf.max(0.5);
            for (pos, score) in scores.iter_mut() {
                let doc = &self.docs[*pos];
                let title = doc.title.as_str();
                let title_l = if title.is_empty() { doc.url.as_str() } else { title };
                let title_lower = title_l.to_lowercase();
                let markers: &[&str] = if raw_intel == query_intel::Intent::Transactional {
                    &["قیمت", "تومان", "ریال", "خرید", "فروش", "تخفیف", "price", "$", "buy"]
                } else {
                    &["آموزش", "راهنما", "چگونه", "چطور", "یادگیری", "دوره", "درس", "tutorial", "guide", "learn", "course"]
                };
                let in_title = markers.iter().any(|m| title_lower.contains(m));
                let in_heading = markers.iter().any(|m| doc.headings.to_lowercase().contains(m));
                if in_title {
                    *score += 0.65 * unit;
                } else if in_heading || markers.iter().any(|m| doc.url.to_lowercase().contains(m)) {
                    *score += 0.35 * unit;
                }
                if markers.iter().any(|m| doc.body.to_lowercase().contains(m)) {
                    *score += 0.12 * unit;
                }
            }
        }

        // Definition / encyclopedia intent («X چیست», «معنی X»): prefer the
        // page whose title names the subject and whose lead actually defines
        // it; store/news/listing pages that merely repeat the word are demoted.
        if matches!(raw_intel, query_intel::Intent::Definition) && filter.is_none() {
            let unit = avg_idf.max(1.5);
            let subject = if subject_mask != 0 { subject_mask } else { all_mask };
            for (pos, score) in scores.iter_mut() {
                let doc = &self.docs[*pos];
                let tmask = title_cov.get(pos).copied().unwrap_or(0);
                let title_subject = (tmask & subject) == subject;
                let lead_tokens = self
                    .doc_tokens
                    .get(*pos)
                    .map(|t| &t[..t.len().min(90)])
                    .unwrap_or(&[]);
                let defines = lead_tokens.iter().any(|t| {
                    matches!(
                        t.as_str(),
                        "است" | "هست" | "یعنی" | "عبارت" | "تعریف" | "نوعی" | "یکی" | "is" | "refers" | "defined"
                    )
                });
                let title_l = doc.title.to_lowercase();
                let noise = ["قیمت", "خرید", "فروش", "تخفیف", "لیست", "اخبار", "بازار", "دانلود", "روز"]
                    .iter()
                    .any(|m| title_l.contains(m));
                if title_subject && (!noise || defines) {
                    *score += 3.0 * unit;
                    if defines {
                        *score += 2.0 * unit;
                    }
                } else if defines && tmask.count_ones() > 0 {
                    *score += 0.4 * unit;
                }
                if noise && !defines {
                    *score *= 0.6;
                }
            }
        }

        // Topical-content quality for non-navigational, non-site queries:
        // homepages whose only match is buried in navigation/footer lists
        // (course catalogues, store menus, tag clouds) are poor answers to a
        // subject query; specific article pages that carry the subject in
        // their title/meta should win instead. Brand/navigational queries
        // and `site:` lookups are exempt.
        let topical = filter.is_none()
            && !matches!(raw_intel, query_intel::Intent::Navigational)
            && subject_mask != 0;
        if topical {
            for (pos, score) in scores.iter_mut() {
                let doc = &self.docs[*pos];
                let tmask = title_cov.get(pos).copied().unwrap_or(0);
                let pmask = primary_cov.get(pos).copied().unwrap_or(0);
                let title_subject = (tmask & subject_mask) == subject_mask;
                let primary_subject = (pmask & subject_mask) == subject_mask;
                let home = is_homepage(doc);
                if home {
                    if !title_subject {
                        // A homepage whose title does not name the subject is
                        // a store/site hub (course catalogue, news portal),
                        // not an answer to an informational question.
                        *score *= if primary_subject { 0.45 } else { 0.32 };
                    } else {
                        *score *= 0.78;
                    }
                } else if title_subject {
                    *score += 2.0 * avg_idf;
                } else {
                    // Articles that only mention the subject in body or nav
                    // lists are weaker than pages titled for the subject.
                    *score *= if !primary_subject && full >= 2 { 0.62 } else { 0.74 };
                }
                // Thin pages whose only match is a nav list shouldn't beat
                // substantive pages with the same terms.
                if !home && doc.body.trim().chars().count() < 350 && !primary_subject {
                    *score *= 0.75;
                }
            }
        }

        // Script-aware prior: a Persian query should not be answered by an
        // English page merely because of a borrowed word or fuzzy n-gram
        // overlap. Applied as a soft penalty so a genuinely bilingual or
        // authoritative page can still surface.
        let query_persian = terms
            .iter()
            .any(|t| t.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)));
        if query_persian {
            for (pos, score) in scores.iter_mut() {
                let doc = &self.docs[*pos];
                if doc.lang.eq_ignore_ascii_case("en") {
                    let title_has_term = self.title_tokens[*pos]
                        .iter()
                        .any(|t| terms.iter().any(|q| q == t));
                    if !title_has_term {
                        *score *= 0.5;
                    }
                }
            }
        }

        // Freshness prior for news/time-sensitive queries: exponential decay
        // from `published_at` (45-day half-ish life), only when the query
        // itself asks for fresh content (اخبار / جدید / امروز / news …).
        if freshness_intent(&terms) {
            let today = today_days();
            for (pos, score) in scores.iter_mut() {
                if let Some(Some(day)) = self.published_days.get(*pos) {
                    let age = (today - *day).max(0) as f64;
                    let fresh = (-age / 45.0).exp();
                    if fresh > 0.02 {
                        *score += 1.5 * fresh * avg_idf.max(0.5);
                    }
                }
            }
        }

        // MWMBl-inspired match-feature bonus (rank_features.rs): prefer docs
        // where the whole query matches early in the title/domain/path/
        // extract, with a URL-length penalty and majority-terms gate. Applied
        // only to the top candidate window so scoring stays fast.
        {
            let mut ranked: Vec<(usize, f64)> =
                scores.iter().map(|(p, s)| (*p, *s)).collect();
            ranked.sort_by(|a, b| {
                b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal)
            });
            ranked.truncate(250);
            let weight = 14.0 * avg_idf.max(0.5);
            for (pos, _) in ranked {
                let doc = &self.docs[pos];
                let (_, path) = rank_features::split_url(&doc.url);
                let extract_buf: String = doc
                    .meta_desc
                    .chars()
                    .take(160)
                    .chain(std::iter::once(' '))
                    .chain(doc.body.chars().take(900))
                    .collect();
                let domain = doc.domain.trim_start_matches("www.");
                let a = self.authority.get(pos).copied().unwrap_or(0.0);
                let domain_score = (a / (a + 3.0)).clamp(0.0, 1.0);
                let f = rank_features::score_document(
                    &terms,
                    &doc.title,
                    &extract_buf,
                    domain,
                    path,
                    doc.url.chars().count(),
                    true,
                    domain_score,
                );
                if f.score > 0.0 {
                    *scores.entry(pos).or_insert(0.0) += weight * f.score;
                }
            }
        }

        let mut hits: Vec<(usize, f64)> = scores.into_iter().collect();
        // Rank by score; ties prefer docs covering more query concepts.
        // (Filtering above already guarantees subject coverage when possible.)
        hits.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    let ca = (covered.get(&a.0).copied().unwrap_or(0) & all_mask).count_ones();
                    let cb = (covered.get(&b.0).copied().unwrap_or(0) & all_mask).count_ones();
                    cb.cmp(&ca)
                })
        });
        // Domain diversity: don't let one site fill a result page. Site:
        // queries are exempt (the user asked for that domain explicitly),
        // including near-duplicate suppression: they asked for every page.
        if filter.is_some() {
            hits.truncate(limit);
        } else {
            // Only a bounded top window can affect the first `limit`
            // results after diversity (2 per domain), so near-duplicate
            // body comparisons stay cheap on large candidate sets.
            let window = limit.saturating_mul(3).max(40).min(hits.len());
            hits.truncate(window);
            // Near-duplicate suppression: mirrored/repeated titles on the
            // same domain rarely add value to a result page.
            hits = self.dedupe_near_duplicate_titles(hits);
            // Mwmbl-style MMR diversity re-ranking: softly demote
            // same-domain / near-duplicate results within the top window
            // before applying the hard per-domain cap.
            hits = crate::mmr::rerank(&self.docs, hits, 50);
            hits = self.diversify_hits(hits, limit, 2);
        }
        hits
    }

    /// Dominant topic label for a document position (empty when unknown).
    pub fn doc_topic(&self, pos: usize) -> &str {
        self.domain_topics.get(pos).map(|s| s.as_str()).unwrap_or("")
    }

    /// Analyze a raw query using the live lexicon (intent/topic/language).
    pub fn analyze_query(&self, raw_query: &str) -> QueryIntel {
        query_intel::analyze(raw_query, &self.lexicon)
    }

    /// Drop same-domain results with near-identical title fingerprints.
    fn dedupe_near_duplicate_titles(&self, hits: Vec<(usize, f64)>) -> Vec<(usize, f64)> {
        let mut kept: Vec<usize> = Vec::new();
        let mut out = Vec::with_capacity(hits.len());
        // Token sets are built once per doc that passes the title check,
        // not once per comparison pair (Wikipedia pages share the
        // «ویکی‌پدیا، دانشنامهٔ آزاد» suffix, so title-only matching pairs
        // many same-domain hits).
        let mut body_sets: HashMap<usize, HashSet<&str>> = HashMap::new();
        for (pos, score) in hits {
            let doc = &self.docs[pos];
            if !body_sets.contains_key(&pos) {
                body_sets.insert(
                    pos,
                    doc.body.as_str().split_whitespace().collect(),
                );
            }
            let mut dup = false;
            for &k in &kept {
                let other = &self.docs[k];
                if !other.domain.eq_ignore_ascii_case(&doc.domain)
                    || !query_intel::near_duplicate_title(&other.title, &doc.title)
                {
                    continue;
                }
                // Same/near-identical title is only a duplicate when the body
                // is also substantially the same; distinct articles often
                // share a template title on the same site.
                if !body_sets.contains_key(&k) {
                    body_sets.insert(
                        k,
                        other.body.as_str().split_whitespace().collect(),
                    );
                }
                let aset = body_sets.get(&k).unwrap();
                let bset = body_sets.get(&pos).unwrap();
                if aset.is_empty() || bset.is_empty() {
                    dup = true;
                    break;
                }
                let inter = aset.intersection(bset).count() as f64;
                let union = (aset.len() + bset.len()) as f64 - inter;
                if union > 0.0 && inter / union >= 0.55 {
                    dup = true;
                    break;
                }
            }
            if !dup {
                kept.push(pos);
                out.push((pos, score));
            }
        }
        out
    }

    /// Most frequent terms (document frequency), for trending chips.
    /// Filters out very short tokens and pure numbers.
    pub fn trending(&self, limit: usize) -> Vec<String> {
        let mut hits: Vec<(&String, usize)> = self
            .postings
            .iter()
            .filter(|(t, _)| t.chars().count() >= 3 && !t.chars().all(|c| c.is_numeric()))
            .map(|(t, l)| (t, l.len()))
            .collect();
        hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        hits.truncate(limit);
        hits.into_iter().map(|(t, _)| t.clone()).collect()
    }

    /// Exact-phrase check against the precomputed field token stream.
    fn matches_phrases_at(&self, pos: usize, phrases: &[Vec<String>]) -> bool {
        if phrases.is_empty() {
            return true;
        }
        let Some(toks) = self.doc_tokens.get(pos) else { return false };
        phrases.iter().all(|ph| {
            ph.is_empty() || toks.windows(ph.len()).any(|w| w == ph.as_slice())
        })
    }

    /// Fast snippet builder: picks the best passage using precomputed
    /// tokenized sentences (no per-query body re-tokenization), falling back
    /// to `make_snippet`'s word-window path when no sentence matches.
    pub fn snippet_for(&self, pos: usize, query_terms: &[String]) -> String {
        let doc = &self.docs[pos];
        if !doc.body.is_empty() && !query_terms.is_empty() {
            let source = doc.body.as_str();
            let term_set: HashSet<&String> = query_terms.iter().collect();
            let mut best: Option<(usize, usize, usize)> = None; // (hits, start, end)
            let sent_toks = &self.sentences[pos];
            for (i, (s, e)) in sentence_ranges(source).into_iter().enumerate() {
                let Some(toks) = sent_toks.get(i) else { break };
                let hits: HashSet<&String> =
                    toks.iter().filter(|t| term_set.contains(t)).collect();
                if best.map(|(h, _, _)| hits.len() > h).unwrap_or(true) && !hits.is_empty() {
                    best = Some((hits.len(), s, e));
                }
            }
            if let Some((_, s, e)) = best {
                let seg = source[s..e].trim();
                let capped: String = seg.chars().take(280).collect();
                let mut out = render_window(capped.trim(), query_terms);
                if s > 0 {
                    out = format!("…{out}");
                }
                if e < source.len() {
                    out.push('…');
                }
                return out;
            }
        }
        make_snippet(doc, query_terms)
    }

    /// Related searches computed from an already-ranked hit list (no second
    /// search pass). Theme words come from top-result titles.
    pub fn related_searches_for_hits(
        &self,
        raw_query: &str,
        hits: &[(usize, f64)],
        limit: usize,
    ) -> Vec<String> {
        let q_terms: HashSet<String> = scoring_terms(&parse_query(raw_query)).into_iter().collect();
        if q_terms.is_empty() || hits.is_empty() {
            return Vec::new();
        }
        let mut scores: HashMap<String, f64> = HashMap::new();
        for (rank, (pos, _)) in hits.iter().take(8).enumerate() {
            if *pos >= self.docs.len() {
                continue;
            }
            let doc = &self.docs[*pos];
            // Higher-ranked results contribute more.
            let weight = 1.0 + 1.0 / (rank as f64 + 1.0);
            let mut seen_here: HashSet<String> = HashSet::new();
            for w in surface_words(&doc.title) {
                let toks = tokenize(&w);
                if toks.is_empty()
                    || toks.iter().any(|t| q_terms.contains(t) || is_stopword(t))
                {
                    continue;
                }
                if w.chars().count() < 2 || w.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                if seen_here.insert(w.clone()) {
                    *scores.entry(w).or_insert(0.0) += weight;
                }
            }
        }
        let mut v: Vec<(String, f64)> = scores.into_iter().collect();
        v.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        let mut out: Vec<String> = v.into_iter().take(limit).map(|(w, _)| w).collect();
        // Enrich with the bilingual lexicon's semantic relations when title
        // themes alone do not fill the limit.
        if out.len() < limit {
            let q_tokens = scoring_terms(&parse_query(raw_query));
            for t in &q_tokens {
                for rel in self.lexicon.related(t).into_iter().chain(self.lexicon.expansions(t)) {
                    if out.len() >= limit {
                        break;
                    }
                    for piece in if rel.contains(' ') { vec![rel.clone()] } else { tokenize(&rel) } {
                        let overlaps_query = tokenize(&rel)
                            .iter()
                            .any(|x| q_terms.contains(x));
                        if piece.chars().count() < 2
                            || overlaps_query
                            || q_terms.contains(&piece)
                            || is_stopword(&piece)
                            || piece.chars().all(|c| c.is_ascii_digit())
                        {
                            continue;
                        }
                        let surface = rel.clone();
                        if !out.iter().any(|x| x == &surface) {
                            out.push(surface);
                            break;
                        }
                        let _ = piece;
                    }
                }
            }
        }
        out
    }

    /// Related searches for a query: recurring themes in the titles of the
    /// top-ranked results, excluding the query's own words. The caller can
    /// fall back to trending terms when this is empty.
    pub fn related_searches(&self, raw_query: &str, limit: usize) -> Vec<String> {
        let hits = self.search(raw_query, 8);
        self.related_searches_for_hits(raw_query, &hits, limit)
    }

    /// Corpus-aware brand check: a title-derived brand (first title token)
    /// only counts when it is UNIQUE among indexed homepages. («فرهنگستان»
    /// starts both apll.ir and ams.ac.ir titles — it is a generic noun,
    /// not a brand, and must not trigger sitelinks for either site.)
    pub fn brand_match_in_corpus(&self, doc: &Doc, query_terms: &[String]) -> bool {
        if domain_brand_match(doc, query_terms) {
            return true;
        }
        let Some(first) = title_first_token(doc) else { return false };
        if !query_terms.iter().any(|t| t == &first) {
            return false;
        }
        let sharers = self
            .docs
            .iter()
            .filter(|d| is_homepage(d) && title_first_token(d).as_deref() == Some(first.as_str()))
            .count();
        sharers <= 1
    }

    /// Per-domain document counts, sorted desc (for stats/TUI).
    pub fn domain_counts(&self) -> Vec<(String, usize)> {
        let mut m: HashMap<String, usize> = HashMap::new();
        for d in &self.docs {
            *m.entry(d.domain.clone()).or_insert(0) += 1;
        }
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v
    }

    /// Sitelink candidates for a domain: the site's MAIN SECTIONS
    /// (topic/category/product landings) — not every page, and not random
    /// dated articles. Only when a domain has fewer than 2 main sections in
    /// the index do we fall back to its most popular pages (max 4), which
    /// matches how Google shows popular deep links for site-name queries.
    pub fn sitelinks_for(
        &self,
        domain: &str,
        exclude_id: usize,
        terms: &[String],
        limit: usize,
    ) -> Vec<Sitelink> {
        let popularity = |doc: &Doc| -> f64 {
            let title_tokens = tokenize(&doc.title);
            let body_tokens = tokenize(&doc.body);
            let mut score = (doc.body.chars().count() as f64) / 2000.0;
            for t in terms {
                if title_tokens.iter().any(|x| x == t) {
                    score += 10.0;
                }
                score += body_tokens.iter().filter(|x| *x == t).count().min(5) as f64;
            }
            score
        };
        let candidates: Vec<&Doc> = self
            .docs
            .iter()
            .filter(|d| {
                d.domain == domain
                    && d.id != exclude_id
                    && !is_homepage(d)
                    && !d.title.trim().is_empty()
            })
            .collect();

        let mut mains: Vec<(f64, &Doc)> = candidates
            .iter()
            .filter(|d| is_main_section(d))
            .map(|d| (popularity(d), *d))
            .collect();
        let use_mains = mains.len() >= 2;

        let scored: Vec<(f64, &Doc)> = if use_mains {
            mains.sort_by(|a, b| {
                b.0.partial_cmp(&a.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.1.title.cmp(&b.1.title))
            });
            mains.truncate(limit.min(6));
            mains
        } else {
            let mut all: Vec<(f64, &Doc)> = candidates
                .into_iter()
                .map(|d| (popularity(d), d))
                .collect();
            all.sort_by(|a, b| {
                b.0.partial_cmp(&a.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.1.title.cmp(&b.1.title))
            });
            all.truncate(limit.min(4));
            all
        };
        scored
            .into_iter()
            .map(|(_, d)| Sitelink {
                title: d.title.clone(),
                url: d.url.clone(),
                description: if !d.meta_desc.is_empty() {
                    d.meta_desc.clone()
                } else {
                    d.body.chars().take(140).collect()
                },
            })
            .collect()
    }

    /// "Did you mean" correction: replace out-of-vocabulary query words with
    /// the closest term in the index vocabulary (bounded edit distance).
    /// Returns None when every word is already known or nothing is close.
    pub fn correct_query(&self, raw_query: &str) -> Option<String> {
        let mut out: Vec<String> = Vec::new();
        let mut changed = false;
        for word in raw_query.split_whitespace() {
            if word.contains(':') || word.starts_with('-') || word.contains('"') {
                out.push(word.to_string());
                continue;
            }
            let toks = tokenize(word);
            let word_len = toks.first().map(|t| t.chars().count()).unwrap_or(0);
            if toks.len() != 1 || word_len < 3 {
                out.push(word.to_string());
                continue;
            }
            let tok = &toks[0];
            if self.postings.contains_key(tok) || is_stopword(tok) {
                out.push(word.to_string());
                continue;
            }
            let max = if word_len <= 4 { 1 } else { 2 };
            let mut best: Option<(usize, usize, &String)> = None;
            for cand in self.postings.keys() {
                let clen = cand.chars().count();
                if clen.abs_diff(word_len) > max {
                    continue;
                }
                let d = edit_distance(tok, cand, max);
                if d == 0 || d > max {
                    continue;
                }
                let df = self.postings.get(cand).map(|v| v.len()).unwrap_or(0);
                let better = match best {
                    None => true,
                    Some((bd, bdf, _)) => d < bd || (d == bd && df > bdf),
                };
                if better {
                    best = Some((d, df, cand));
                }
            }
            match best {
                Some((_, _, cand)) => {
                    out.push(cand.clone());
                    changed = true;
                }
                None => out.push(word.to_string()),
            }
        }
        if changed {
            Some(out.join(" "))
        } else {
            None
        }
    }

    /// Autocomplete suggestions: title-phrase completions first (surface
    /// forms, e.g. «هوش مص» -> «هوش مصنوعی»), then dictionary word completions.
    pub fn suggest(&self, prefix_raw: &str, limit: usize) -> Vec<String> {
        let q = normalize(prefix_raw)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let mut out: Vec<String> = Vec::new();
        if q.chars().count() >= 2 {
            let start = self
                .title_phrases
                .partition_point(|(p, _)| p.as_str() < q.as_str());
            let mut matches: Vec<(&String, u32)> = Vec::new();
            for (phrase, count) in &self.title_phrases[start..] {
                if !phrase.starts_with(&q) {
                    break;
                }
                matches.push((phrase, *count));
            }
            matches.sort_by(|a, b| {
                b.1.cmp(&a.1)
                    .then_with(|| a.0.len().cmp(&b.0.len()))
                    .then_with(|| a.0.cmp(b.0))
            });
            for (phrase, _) in matches.into_iter().take(limit) {
                out.push(phrase.clone());
            }
            if out.len() >= limit {
                return out;
            }
        }
        // Fallback / augmentation: term-dictionary completion of the last
        // token. Only for single-token prefixes; full multi-token or question
        // queries must not be "completed" into random vocabulary variants
        // (e.g. «ماینکرفت چیست؟» -> چیست/چیستی/چیستند).
        let multi_or_question = q.contains(char::is_whitespace)
            || q.contains('?')
            || q.contains('؟')
            || prefix_raw.contains('?')
            || prefix_raw.contains('؟');
        let toks = tokenize(prefix_raw);
        let prefix = toks.last().cloned().unwrap_or_default();
        if !multi_or_question && prefix.chars().count() >= 2 {
            let mut hits: Vec<(&String, usize)> = self
                .postings
                .iter()
                .filter(|(t, _)| t.starts_with(&prefix))
                .map(|(t, l)| (t, l.len()))
                .collect();
            hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
            for (t, _) in hits {
                if out.len() >= limit {
                    break;
                }
                if !out.iter().any(|x| x == t) {
                    out.push(t.clone());
                }
            }
        }
        out
    }
}

fn url_path(url: &str) -> &str {
    let after = url.split("://").nth(1).unwrap_or(url);
    match after.find('/') {
        Some(i) => after[i..].split('?').next().unwrap_or("/"),
        None => "/",
    }
}

/// True for pages that add no useful search result: empty/loading shells,
/// placeholder titles and dictionary/import junk that auto-crawl picked up.
pub fn is_low_value_doc(doc: &Doc) -> bool {
    let host = canon_domain(&doc.domain);
    if host == "wiktionary.org" || host.ends_with(".wiktionary.org") {
        return true;
    }
    let title = doc.title.trim();
    let body_len = doc.body.trim().chars().count();
    let meta_len = doc.meta_desc.trim().chars().count();
    let low_title = title.to_lowercase();
    // Wikipedia/Wikimedia project-namespace pages (policy, WikiProject,
    // maintenance bots) are meta pages, not encyclopedia answers.
    let flat_title: String = low_title
        .chars()
        .filter(|c| *c != '\u{200C}')
        .collect();
    if flat_title.starts_with("ویکیپدیا:")
        || flat_title.starts_with("wikipedia:")
        || flat_title.starts_with("رده:")
        || flat_title.starts_with("category:")
        || flat_title.starts_with("الگو:")
        || flat_title.starts_with("template:")
        || flat_title.starts_with("پرونده:")
        || flat_title.starts_with("file:")
    {
        return true;
    }
    if matches!(
        low_title.as_str(),
        "بارگذاری" | "loading" | "redirecting" | "page not found" | "404"
            | "not found" | "just a moment..." | "access denied"
    ) || low_title.contains("internal server error")
        || low_title.contains("server error")
        || low_title.starts_with("500 -")
    {
        return true;
    }
    if title.is_empty() && meta_len == 0 && body_len < 120 {
        return true;
    }
    // Redirect / error / parking placeholders mistakenly served as 200 HTML.
    let low_body = doc.body.to_lowercase();
    let placeholder = [
        "transferring to the website",
        "در ﺣﺎل اﻧﺘﻘﺎل ﺑﻪ ﺳﺎﯾﺖ",
        "در حال انتقال به سایت",
        "service unavailable",
        "account suspended",
        "this domain name is for sale",
        "domain name is for sale",
        "sorry , this page isn",
        "not found http error",
        "500 - internal server error",
        "403 - forbidden",
        "url you requested has been blocked",
        "index of /",
        "بروز خطا در سیستم",
        "دسترسی به این صفحه میسر نمی",
        "صفحه یافت نشد",
        "سایت یافت نشد",
        "it's work",
        "بارگذاری بیشتر از حد معمول",
        "در حال به روزرسانی",
    ];
    if body_len < 420 && placeholder.iter().any(|j| low_body.contains(j)) {
        return true;
    }
    false
}

/// True when the doc URL is the site root (`https://domain/` or no path).
pub fn is_homepage(doc: &Doc) -> bool {
    let path = url_path(&doc.url);
    path.is_empty() || path == "/"
}

/// Hostnames recognized as news outlets/agencies (Persian and English).
pub fn is_news_domain(host: &str) -> bool {
    const EXACT: &[&str] = &[
        "digiato.com", "zoomit.ir", "gadgetnews.ir", "khabaronline.ir",
        "akharinkhabar.ir", "khabarfoori.com", "mehrnews.com", "farsnews.ir",
        "irna.ir", "isna.ir", "ilna.ir", "yjc.ir", "tasnimnews.com",
        "hamshahri.org", "donya-e-eqtesad.com", "sharghdaily.com",
        "etemadnewspaper.ir", "jamejamonline.ir", "asriran.com", "fararu.com",
        "entekhab.ir", "tabnak.ir", "rouydad24.ir", "citna.ir", "digiro.ir",
        "parsfootball.com", "varzesh3.com", "bbc.com", "bbc.co.uk", "cnn.com",
        "reuters.com", "apnews.com", "aljazeera.com", "theguardian.com",
        "nytimes.com", "washingtonpost.com", "wsj.com", "bloomberg.com",
        "techcrunch.com", "theverge.com", "arstechnica.com", "wired.com",
        "engadget.com", "theinformation.com", "axios.com", "npr.org",
    ];
    if EXACT.contains(&host) || EXACT.iter().any(|d| host.ends_with(&format!(".{d}"))) {
        return true;
    }
    ["news", "khabar", "akhbar", "press", "journal", "herald", "tribune"]
        .iter()
        .any(|k| host.contains(k))
}

fn looks_like_article_path(segs: &[&str]) -> bool {
    let last = segs.last().copied().unwrap_or("").to_lowercase();
    let section = segs.iter().any(|s| {
        matches!(
            s.to_lowercase().as_str(),
            "news" | "article" | "articles" | "story" | "stories" | "post" | "posts"
                | "blog" | "mag" | "magazine" | "press" | "akhbar" | "اخبار" | "روزنامه"
        )
    });
    if section {
        return true;
    }
    // Dated permalinks: /1404/09/slug or /2025/12/slug.
    if segs.len() >= 2
        && segs[..segs.len() - 1]
            .iter()
            .any(|s| s.len() == 4 && s.chars().all(|c| c.is_ascii_digit()))
    {
        return true;
    }
    // Long hyphenated slug (e.g. digiato.com/section/long-article-slug).
    last.chars().count() >= 22 && (last.contains('-') || last.contains('_'))
}

/// True when a document is a real news article for the «اخبار» section:
/// rejects homepages, category/topic/tag/archive/listing pages and wiki
/// reference pages, and requires news-outlet or article-path signals.
pub fn is_news_doc(doc: &Doc) -> bool {
    if is_low_value_doc(doc) || is_homepage(doc) {
        return false;
    }
    let host = canon_domain(&doc.domain);
    if host.ends_with("wikipedia.org") || host.ends_with("wiktionary.org") {
        return false;
    }
    let url = doc.url.to_lowercase();
    let path = url_path(&url);
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return false;
    }
    const REJECT_SEG: &[&str] = &[
        "topic", "topics", "tag", "tags", "category", "categories", "author",
        "authors", "archive", "search", "user", "users", "profile", "login",
        "signup", "showcase", "lists", "list", "cart", "checkout", "shop",
        "store", "product", "products", "forum", "feed", "rss", "page",
    ];
    if segs
        .iter()
        .any(|s| REJECT_SEG.contains(&s.to_lowercase().as_str()))
    {
        return false;
    }
    // Bare channel roots like /news or /akhbar are listings, not articles.
    if segs.len() == 1
        && matches!(
            segs[0].to_lowercase().as_str(),
            "news" | "akhbar" | "press" | "اخبار" | "خبر" | "روزنامه"
        )
    {
        return false;
    }
    let title = doc.title.trim();
    let tlen = title.chars().count();
    if !(12..=160).contains(&tlen) {
        return false;
    }
    let tl = title.to_lowercase();
    const BAD_PREFIX: &[&str] = &[
        "دانلود ", "خرید ", "فروشگاه ", "لیست ", "آرشیو ", "صفحه اصلی",
        "درباره ما", "تماس با ما", "ورود", "ثبت نام", "قیمت لحظه‌ای",
    ];
    if BAD_PREFIX.iter().any(|p| tl.starts_with(p)) {
        return false;
    }
    let news_domain = is_news_domain(&host);
    let article_path = looks_like_article_path(&segs);
    let long_slug = segs
        .last()
        .map(|s| s.chars().count() >= 22)
        .unwrap_or(false);
    let has_date = doc.published_at.trim().chars().count() >= 8;
    let title_news = [
        "خبر", "اخبار", "گزارش", "اعلام", "افشا", "رونمایی", "منتشر", "عرضه",
        "افزایش", "کاهش", "درگذشت", "انتخاب", "برگزاری", "امضا", "تصویب",
        "هشدار", "پیش‌بینی", "نتایج", "آغاز", "پایان", "امروز", "دیروز",
        "هفته", "ماه", "سال", "درصد", "میلیون", "میلیارد", "هزار", "واکنش",
        "تایید", "تأیید", "ممنوع", "دستگیری", "بازداشت", "قرارداد", "همکاری",
        "سرمایه", "بازار", "سود", "زیان", "بانک", "ارز", "دلار", "نفت",
        "برق", "گرما", "سرما", "بارش", "زلزله", "سیل", "آتش", "تصادف",
        "قطار", "هواپیما", "فضا", "ماهواره", "موشک", "هسته", "تحریم",
        "مذاکره", "توافق", "سفر", "وزیر", "رئیس", "نماینده", "مجلس", "دولت",
        "شهرداری", "استاندار", "فرماندار", "پلیس", "دادگاه", "زندان", "پرونده",
        "حکم", "شکایت", "هک", "امنیت", "فیلتر", "اینترنت", "شبکه", "اپراتور",
        "موبایل", "گوشی", "لپ‌تاپ", "کامپیوتر", "نرم‌افزار", "سخت‌افزار",
        "تراشه", "پردازنده", "هوش مصنوعی", "ربات", "بازی", "فیلم", "سریال",
        "سینما", "موسیقی", "جشنواره", "ورزش", "فوتبال", "والیبال", "لیگ",
        "تیم", "بازیکن", "مربی", "مسابقه", "قهرمان", "جام", "گل", "برد",
        "باخت", "تساوی", "news", "report", "announce", "launch", "update",
        "latest", "says", "said", "first", "major", "record", "growth", "cuts",
        "rise", "falls", "wins", "deal", "plan", "review", "model", "space",
        "market", "price", "stock", "election", "government", "court",
        "police", "new",
    ]
    .iter()
    .any(|c| tl.contains(c));
    (news_domain && (article_path || (has_date && (title_news || long_slug))))
        || (article_path && has_date && title_news)
        || (article_path && long_slug && title_news)
}

/// True for structural "main section" pages of a site (topic/category/product
/// landings, single-segment pages like /about) — as opposed to dated news
/// articles (`/{section}/{long-slug}`), tag archives, and author pages.
/// Sitelinks must show main sections, not random articles.
pub fn is_main_section(doc: &Doc) -> bool {
    let path = url_path(&doc.url);
    if path.contains("/label/") || path.contains("/author/") || path.contains("/tag/") {
        return false;
    }
    if path.starts_with("/topic/")
        || path.starts_with("/category/")
        || path.starts_with("/products/")
        || path.starts_with("/product/")
    {
        return true;
    }
    // Single-segment paths (/about-us, /app) are site-level pages.
    path.trim_matches('/').split('/').filter(|s| !s.is_empty()).count() == 1
}

/// Sitelinks are only for NAVIGATIONAL queries: the user is looking for the
/// site itself, not for content that happens to be on the site.
/// Eligible iff a query term is the site brand (domain label or first title
/// token, e.g. "digiato" / «دیجیاتو»), or every query term appears in the
/// homepage's TITLE (deliberately NOT body/headlines or meta, which on a
/// homepage routinely mention topics the site merely covers).
/// Strong navigational signal: a query term IS the site brand
/// (domain label, e.g. `digiato`, or first title token, e.g. «دیجیاتو»).
pub fn sitelinks_brand_match(doc: &Doc, query_terms: &[String]) -> bool {
    if query_terms.is_empty() || !is_homepage(doc) {
        return false;
    }
    if domain_brand_match(doc, query_terms) {
        return true;
    }
    match tokenize(&doc.title).first() {
        Some(first) => query_terms.iter().any(|t| t == first),
        None => false,
    }
}

/// Domain-label brand only (`digiato` in `digiato.com`) — corpus-independent.
pub fn domain_brand_match(doc: &Doc, query_terms: &[String]) -> bool {
    let label = doc.domain.trim_start_matches("www.").split('.').next().unwrap_or("");
    !label.is_empty() && query_terms.iter().any(|t| t == label)
}

/// First token of the homepage title (brand candidate in Persian titles).
pub fn title_first_token(doc: &Doc) -> Option<String> {
    tokenize(&doc.title).first().cloned()
}

pub fn sitelinks_eligible(doc: &Doc, query_terms: &[String]) -> bool {
    if query_terms.is_empty() || !is_homepage(doc) {
        return false;
    }
    // Domain-label brand only here; title-derived brands are corpus-checked
    // by the caller (see Index::brand_match_in_corpus).
    if domain_brand_match(doc, query_terms) {
        return true;
    }
    if query_terms.len() > 4 {
        return false;
    }
    // Identity = TITLE only. Meta descriptions routinely mention topics the
    // site merely covers (e.g. a courses blog whose meta mentions AI) —
    // matching those for a topic query is exactly the false positive this
    // gate exists to prevent.
    let identity = tokenize(&doc.title);
    query_terms.iter().all(|t| identity.contains(t))
}

#[derive(Debug, Clone)]
pub struct Sitelink {
    pub title: String,
    pub url: String,
    pub description: String,
}

pub fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// Query-biased snippet with `<mark>` highlighting. Returns HTML (escaped).
pub fn make_snippet(doc: &Doc, query_terms: &[String]) -> String {
    let source = if !doc.body.is_empty() { doc.body.as_str() } else { &doc.meta_desc };
    // Passage-first snippets: if one sentence concentrates the query terms,
    // show that sentence (this is what makes long questions answerable).
    {
        let term_set: HashSet<&String> = query_terms.iter().collect();
        let mut best: Option<(usize, usize, usize)> = None; // (hits, start, end)
        for (s, e) in sentence_ranges(source) {
            let seg = &source[s..e];
            let hits: HashSet<String> = tokenize(seg).into_iter().filter(|t| term_set.contains(t)).collect();
            if best.map(|(h, _, _)| hits.len() > h).unwrap_or(true) && !hits.is_empty() {
                best = Some((hits.len(), s, e));
            }
        }
        if let Some((_, s, e)) = best {
            let seg = source[s..e].trim();
            let capped: String = seg.chars().take(280).collect();
            let mut out = render_window(capped.trim(), query_terms);
            if s > 0 {
                out = format!("…{out}");
            }
            if e < source.len() {
                out.push('…');
            }
            return out;
        }
    }
    // Find first word (by char index) whose normalized form matches a query term.
    let mut best: Option<(usize, usize)> = None; // byte range of matched word
    for (start, _) in source.char_indices() {
        if start > 0 {
            let prev = source[..start].chars().next_back().unwrap();
            if prev.is_alphanumeric() {
                continue;
            }
        }
        let end = source[start..]
            .char_indices()
            .find(|(_, c)| !c.is_alphanumeric())
            .map(|(i, _)| start + i)
            .unwrap_or(source.len());
        let w = &source[start..end];
        let norm = crate::tokenizer::normalize(w);
        if query_terms.iter().any(|t| t == &norm) {
            best = Some((start, end));
            break;
        }
    }
    let (s, e) = match best {
        Some((s, e)) => {
            // Expand ~90 chars each side, then snap outward to word boundaries.
            let mut lo = s;
            for _ in 0..90 {
                match source[..lo].char_indices().next_back() {
                    Some((i, _)) => lo = i,
                    None => break,
                }
            }
            while lo > 0 {
                let (pi, pc) = source[..lo].char_indices().next_back().unwrap();
                if pc.is_alphanumeric() {
                    lo = pi;
                } else {
                    break;
                }
            }
            let mut hi = e;
            for _ in 0..90 {
                match source[hi..].chars().next() {
                    Some(c) => hi += c.len_utf8(),
                    None => break,
                }
            }
            while hi < source.len() {
                let c = source[hi..].chars().next().unwrap();
                if c.is_alphanumeric() {
                    hi += c.len_utf8();
                } else {
                    break;
                }
            }
            (lo, hi)
        }
        None => (0, source.char_indices().nth(220).map(|(i, _)| i).unwrap_or(source.len())),
    };
    let window = &source[s..e];
    let mut out = render_window(window, query_terms);
    if s > 0 {
        out = format!("…{out}");
    }
    if e < source.len() {
        out.push('…');
    }
    out
}

fn render_window(window: &str, query_terms: &[String]) -> String {
    let mut out = String::new();
    let mut pos = 0usize;
    let bytes = window.as_bytes();
    let mut i = 0usize;
    // Iterate by char indices, grouping into word / non-word runs.
    let mut chars: Vec<(usize, char)> = window.char_indices().collect();
    chars.push((window.len(), '\0'));
    while i + 1 < chars.len() {
        let (start, c) = chars[i];
        if start < pos {
            i += 1;
            continue;
        }
        if c.is_alphanumeric() {
            let mut j = i;
            while j + 1 < chars.len() && chars[j + 1].1.is_alphanumeric() {
                j += 1;
            }
            let end = chars[j + 1].0;
            let w = &window[start..end];
            let norm = crate::tokenizer::normalize(w);
            if query_terms.iter().any(|t| t == &norm) {
                out.push_str("<mark>");
                out.push_str(&html_escape(w));
                out.push_str("</mark>");
            } else {
                out.push_str(&html_escape(w));
            }
            pos = end;
            i = j + 1;
        } else {
            let mut j = i;
            // chars[len-1] is the ('\0') sentinel; never walk past it.
            while j + 1 < chars.len().saturating_sub(1) && !chars[j + 1].1.is_alphanumeric() {
                j += 1;
            }
            let end = chars.get(j + 1).map(|c| c.0).unwrap_or(window.len());
            out.push_str(&html_escape(&window[start..end]));
            pos = end;
            i = j + 1;
        }
        let _ = bytes;
    }
    out
}

/// Small built-in demo corpus (fa/ar/en) so `seed-demo` works fully offline.
pub fn demo_docs() -> Vec<Doc> {
    let raw: Vec<(&str, &str, &str, &str, &str, &str)> = vec![
        (
            "https://example.org/fa/python-tutorial",
            "آموزش پایتون از صفر",
            "مقدمه‌ای بر زبان برنامه‌نویسی پایتون، متغیرها، حلقه‌ها و توابع با مثال‌های عملی فارسی.",
            "آموزش پایتون برنامه‌نویسی پایتون حلقه تابع مثال",
            "یادگیری پایتون برای مبتدیان با پروژه‌های عملی و تمرین‌های قدم‌به‌قدم. این دوره شامل آموزش متغیرها، شرط‌ها، حلقه‌ها و کار با فایل‌هاست.",
            "fa",
        ),
        (
            "https://example.org/fa/ai-future",
            "هوش مصنوعی و آینده آن",
            "نگاهی به پیشرفت‌های اخیر هوش مصنوعی، یادگیری ماشین و تاثیر آن بر مشاغل و زندگی روزمره.",
            "هوش مصنوعی یادگیری ماشین آینده فناوری",
            "هوش مصنوعی با یادگیری ماشین و شبکه‌های عصبی در حال تغییر صنایع است. از سلامت تا آموزش، کاربردهای هوش مصنوعی هر روز گسترش می‌یابد.",
            "fa",
        ),
        (
            "https://example.org/en/rust-guide",
            "Rust Programming Guide",
            "A practical introduction to Rust systems programming, ownership, borrowing and lifetimes.",
            "Rust programming ownership lifetimes",
            "Rust is a systems programming language focused on safety, speed and concurrency. Ownership and borrowing rules prevent memory errors at compile time.",
            "en",
        ),
        (
            "https://example.org/ar/arabic-poetry",
            "الشعر العربي الحديث",
            "نظرة على تطور الشعر العربي الحديث وأعلامه ومدارسه الأدبية.",
            "الشعر العربي الأدب الحديث",
            "مر الشعر العربي عبر عصور عديدة، من الجاهلية إلى الحداثة، وحمل هموم الإنسان وقضاياه عبر الأجيال.",
            "ar",
        ),
        (
            "https://example.org/fa/search-engines",
            "موتور جستجو چطور کار می‌کند؟",
            "خزش، ایندکس و رتبه‌بندی: موتور جستجو صفحات را چطور پیدا و رتبه‌بندی می‌کند؟",
            "موتور جستجو ایندکس رتبه‌بندی خزش",
            "موتور جستجو وب را خزش می‌کند، متن صفحات را ایندکس می‌کند و با الگوریتم‌هایی مثل رتبه صفحه و بی‌ام‌بی‌ام‌اف به پرسمان پاسخ می‌دهد.",
            "fa",
        ),
        (
            "https://example.org/fa/ramadan-history",
            "تاریخچه ماه رمضان",
            "معرفی ماه مبارک رمضان، آیین‌ها و آداب آن در فرهنگ‌های مختلف.",
            "رمضان تاریخچه آیین روزه",
            "ماه رمضان نزد مسلمانان ماه روزه و عبادت است و در فرهنگ‌های گوناگون آیین‌ها و سنت‌های خاص خود را دارد.",
            "fa",
        ),
    ];
    raw.into_iter()
        .enumerate()
        .map(|(i, (url, title, meta, headings, body, lang))| Doc {
            id: i,
            url: url.to_string(),
            domain: url
                .strip_prefix("https://")
                .unwrap_or(url)
                .split('/')
                .next()
                .unwrap_or("")
                .to_string(),
            title: title.to_string(),
            meta_desc: meta.to_string(),
            headings: headings.to_string(),
            body: body.to_string(),
            lang: lang.to_string(),
            published_at: String::new(),
            outlinks: Vec::new(),         unsafe_flag: false })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx() -> Index {
        Index::from_docs(demo_docs())
    }

    #[test]
    fn joined_persian_compound_matches_spaced_query() {
        let mk = |id: usize, url: &str, title: &str, body: &str| Doc {
            id,
            url: url.into(),
            domain: "example.ir".into(),
            title: title.into(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.into(),
            lang: "fa".into(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let ix = Index::from_docs(vec![
            mk(0, "https://a.ir/1", "زبان‌های وب", "جاوا و اسکریپت در وب استفاده می‌شوند"),
            mk(1, "https://a.ir/2", "آموزش جاوااسکریپت", "جاوااسکریپت یک زبان برنامه‌نویسی پویا برای وب است"),
        ]);
        let hits = ix.search("جاوا اسکریپت", 5);
        assert!(!hits.is_empty());
        assert_eq!(ix.docs()[hits[0].0].url, "https://a.ir/2");
    }

    #[test]
    fn single_term_brand_title_beats_body_footer_mentions() {
        let mk = |i: usize, domain: &str, url: &str, title: &str, body: &str| Doc {
            id: i,
            url: url.to_string(),
            domain: domain.to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".to_string(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let docs = vec![
            mk(0, "myket.ir", "https://myket.ir/", "مایکت | دانلود بازی و برنامه اندروید", "فروشگاه مایکت"),
            mk(1, "shad.ir", "https://shad.ir/", "دانلود شاد", "برای دریافت از مایکت اقدام کنید. مایکت مایکت"),
            mk(2, "other.ir", "https://other.ir/", "خبر علمی", "برنامه را از مایکت نصب کنید. مایکت"),
            mk(3, "third.ir", "https://third.ir/", "مقاله", "مایکت را باز کنید"),
        ];
        let ix = Index::from_docs(docs);
        let hits = ix.search("مایکت", 10);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(ix.docs()[hits[0].0].domain, "myket.ir");
    }

    #[test]
    fn duplicate_doc_ids_do_not_alias_postings_or_snippets() {
        let mk = |id: usize, url: &str, title: &str, body: &str| Doc {
            id,
            url: url.into(),
            domain: "example.ir".into(),
            title: title.into(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.into(),
            lang: "fa".into(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let ix = Index::from_docs(vec![
            mk(7, "https://a.ir/1", "آلفا فناوری", "آلفا یک شرکت فناوری اطلاعات و نرم‌افزار است."),
            mk(7, "https://a.ir/2", "بتا ورزش", "بتا یک باشگاه ورزشی قدیمی در شهر بزرگ است."),
        ]);
        assert_ne!(ix.docs()[0].id, ix.docs()[1].id);
        let alpha = ix.search("آلفا", 5);
        assert_eq!(ix.docs()[alpha[0].0].url, "https://a.ir/1");
        let beta = ix.search("بتا", 5);
        assert_eq!(ix.docs()[beta[0].0].url, "https://a.ir/2");
    }

    #[test]
    fn title_match_wins() {
        let ix = idx();
        let hits = ix.search("آموزش پایتون", 5);
        assert!(!hits.is_empty());
        assert!(ix.docs()[hits[0].0].title.contains("پایتون"), "{:?}", ix.docs()[hits[0].0].title);
    }

    #[test]
    fn zwnj_query_matches_joined_doc_text() {
        let ix = idx();
        let hits = ix.search("می‌کند", 5); // doc text has می‌کند too; query variants must find it
        assert!(hits.iter().any(|(i, _)| ix.docs()[*i].url.contains("search-engines")));
    }

    #[test]
    fn site_filter() {
        let ix = idx();
        let hits = ix.search("site:example.org هوش مصنوعی", 5);
        assert!(!hits.is_empty());
        let bare = ix.search("site:example.org", 10);
        assert_eq!(bare.len(), 6);
    }

    #[test]
    fn suggest_by_prefix() {
        let ix = idx();
        let s = ix.suggest("پایتو", 5);
        assert!(s.iter().any(|t| t.starts_with("پایتون")), "{s:?}");
    }

    #[test]
    fn snippet_highlights() {
        let docs = demo_docs();
        let doc = &docs[0];
        let snip = make_snippet(doc, &tokenize("پایتون"));
        assert!(snip.contains("<mark>پایتون</mark>"), "{snip}");
    }

    #[test]
    fn trending_and_domains() {
        let ix = idx();
        let t = ix.trending(5);
        assert!(!t.is_empty() && t.iter().all(|w| w.chars().count() >= 3), "{t:?}");
        assert_eq!(ix.domain_counts(), vec![("example.org".to_string(), 6)]);
    }

    #[test]
    fn snippet_window_ending_in_punctuation_does_not_panic() {
        // Regression: window ending in '.' walked past the sentinel in render_window.
        let mut doc = demo_docs().into_iter().next().unwrap();
        doc.body = "این یک متن نمونه است که با نقطه تمام می‌شود.".to_string();
        let s = make_snippet(&doc, &tokenize("ناموجود"));
        assert!(s.contains("نقطه"), "{s}");
    }

    #[test]
    fn sitelinks_for_domain() {
        let mk = |id: usize, url: &str, title: &str, body: &str| Doc {
            id,
            url: url.to_string(),
            domain: "digiato.com".to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".to_string(),
            published_at: String::new(),
            outlinks: Vec::new(),         unsafe_flag: false };
        let docs = vec![
            mk(0, "https://digiato.com/", "دیجیاتو", "صفحه اصلی"),
            mk(1, "https://digiato.com/news/ai", "خبر هوش مصنوعی", "هوش مصنوعی امروز"),
            mk(2, "https://digiato.com/news/car", "خبر خودرو", "بازار خودرو"),
            mk(3, "https://digiato.com/news/empty", "", "بدون عنوان"),
        ];
        let ix = Index::from_docs(docs);
        assert!(is_homepage(&ix.docs()[0]));
        assert!(!is_homepage(&ix.docs()[1]));
        let links = ix.sitelinks_for("digiato.com", 0, &tokenize("هوش مصنوعی"), 8);
        assert_eq!(links.len(), 2, "{links:?}");
        assert_eq!(links[0].title, "خبر هوش مصنوعی"); // most popular (query match) first
    }

    #[test]
    fn sitelinks_only_for_navigational_queries() {
        // Digiato homepage from the real corpus (title/meta identity fields).
        let hp = Doc {
            id: 0,
            url: "https://digiato.com/".to_string(),
            domain: "digiato.com".to_string(),
            title: "دیجیاتو - هر لحظه با اخبار فناوری".to_string(),
            meta_desc: "مرجع اخبار فناوری".to_string(),
            headings: "آن مقالات سایت".to_string(),
            body: "متن خبر درباره Rattle و زبان برنامه‌نویسی".to_string(),
            lang: "fa".to_string(),
            published_at: String::new(),
            outlinks: Vec::new(),         unsafe_flag: false };
        // Content query (a language name an article covers) -> NOT eligible.
        assert!(!sitelinks_eligible(&hp, &tokenize("Rattle")));
        assert!(!sitelinks_eligible(&hp, &tokenize("هوش مصنوعی")));
        assert!(!sitelinks_eligible(&hp, &tokenize("زبان برنامه‌نویسی")));
        // Site-name queries -> eligible (brand token, latin or Persian).
        assert!(sitelinks_eligible(&hp, &tokenize("دیجیاتو")));
        assert!(sitelinks_eligible(&hp, &tokenize("digiato")));
        // Title-identity query -> eligible; meta-only topic mention -> NOT.
        assert!(sitelinks_eligible(&hp, &tokenize("اخبار فناوری")));
        let mut meta_topic = hp.clone();
        meta_topic.meta_desc = "آموزش هوش مصنوعی و برنامه‌نویسی".to_string();
        assert!(!sitelinks_eligible(&meta_topic, &tokenize("هوش مصنوعی")));
        // Non-homepage docs never eligible.
        let mut art = hp.clone();
        art.url = "https://digiato.com/news/rattle".to_string();
        assert!(!sitelinks_eligible(&art, &tokenize("دیجیاتو")));
    }

    #[test]
    fn sitelinks_prefer_main_sections_over_articles() {
        let mk = |id: usize, url: &str, title: &str, body: &str| Doc {
            id,
            url: url.to_string(),
            domain: "digiato.com".to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".to_string(),
            published_at: String::new(),
            outlinks: Vec::new(),         unsafe_flag: false };
        let docs = vec![
            mk(0, "https://digiato.com/", "دیجیاتو", "خانه"),
            mk(1, "https://digiato.com/topic/tech", "فناوری", "بخش فناوری"),
            mk(2, "https://digiato.com/topic/car", "خودرو", "بخش خودرو"),
            mk(3, "https://digiato.com/artificial-intelligence/google-gemini-helium", "گوگل جمینای هلیوم", "گوگل از جمینای رونمایی کرد " .repeat(20).as_str()),
            mk(4, "https://digiato.com/label/ai", "هوش مصنوعی", "آرشیو برچسب"),
        ];
        let ix = Index::from_docs(docs);
        assert!(is_main_section(&ix.docs()[1]));
        assert!(!is_main_section(&ix.docs()[3])); // dated article
        assert!(!is_main_section(&ix.docs()[4])); // tag archive
        let links = ix.sitelinks_for("digiato.com", 0, &tokenize("دیجیاتو"), 8);
        // Only main sections — the article must NOT appear once >=2 mains exist.
        assert_eq!(links.len(), 2, "{links:?}");
        assert!(links.iter().all(|l| l.url.contains("/topic/")), "{links:?}");
    }

    #[test]
    fn semantic_synonym_and_ngram_recall() {
        let mk = |id: usize, url: &str, title: &str, body: &str| Doc {
            id,
            url: url.to_string(),
            domain: "example.org".to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".to_string(),
            published_at: String::new(),
            outlinks: Vec::new(),         unsafe_flag: false };
        let docs = vec![
            mk(0, "https://example.org/mobile", "بررسی موبایل جدید", "این موبایل صفحه نمایش بزرگی دارد و باتری آن قوی است."),
            mk(1, "https://example.org/cooking", "آشپزی در خانه", "طرز تهیه قیمه و خورشت با دستور کامل."),
            mk(2, "https://example.org/python", "آموزش پایتون", "یادگیری برنامه‌نویسی پایتون از صفر با مثال."),
        ];
        let ix = Index::from_docs(docs);
        // Synonym: گوشی -> موبایل doc must be recalled/ranked.
        let hits = ix.search("گوشی جدید", 5);
        assert!(hits.iter().any(|(i, _)| ix.docs()[*i].url.contains("mobile")), "{hits:?}");
        // Char n-gram fuzzy: misspelled پایتونن still finds the Python doc.
        let hits = ix.search("پایتونن", 5);
        assert!(hits.iter().any(|(i, _)| ix.docs()[*i].url.contains("python")), "{hits:?}");
        // Stemming bridge: برنامه‌نویسی query forms vs program doc (already) and
        // plural کتابها-style morphology via grams.
        let hits = ix.search("برنامه نویسی", 5);
        assert!(!hits.is_empty());
    }

    #[test]
    fn long_sentence_query_finds_answer_doc() {
        let ix = idx();
        // Natural-language question with stopwords + ZWNJ; content terms must win.
        let hits = ix.search("چگونه هوش مصنوعی در آینده زندگی ما را تغییر می‌دهد؟", 5);
        assert!(!hits.is_empty());
        assert!(
            hits.iter().take(2).any(|(i, _)| ix.docs()[*i].url.contains("ai-future")),
            "{hits:?}"
        );
    }

    #[test]
    fn snippet_uses_best_passage() {
        let mut doc = demo_docs().into_iter().next().unwrap();
        doc.body = "این جمله درباره آشپزی و دستور پخت است و ربطی به موضوع ما ندارد. \
جمله دوم هم درباره سفر و گردشگری است. یادگیری پایتون با تمرین مداوم ساده می‌شود و هر کسی می‌تواند آن را بیاموزد. \
جمله آخر درباره فوتبال است.".to_string();
        doc.title = "راهنما".to_string();
        let snip = make_snippet(&doc, &tokenize("یادگیری پایتون تمرین"));
        assert!(snip.contains("یادگیری") && snip.contains("پایتون"), "{snip}");
        assert!(!snip.contains("آشپزی"), "{snip}");
    }

    #[test]
    fn old_docs_json_without_outlinks_still_loads() {
        // Corpus files written before the outlinks field existed must load.
        let old = r#"{"id":0,"url":"https://digiato.com/","domain":"digiato.com","title":"t","meta_desc":"","headings":"","body":"b","lang":"fa"}"#;
        let d: Doc = serde_json::from_str(old).expect("backward-compatible load");
        assert!(d.outlinks.is_empty() && d.published_at.is_empty());
    }

    #[test]
    fn shared_title_word_is_not_a_brand() {
        // «فرهنگستان» starts both apll.ir and ams.ac.ir titles: generic noun,
        // not a brand. «دیجیاتو» is unique to one homepage: a real brand.
        let mk = |id: usize, url: &str, domain: &str, title: &str| Doc {
            id,
            url: url.to_string(),
            domain: domain.to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: String::new(),
            lang: "fa".to_string(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let ix = Index::from_docs(vec![
            mk(0, "https://apll.ir/", "apll.ir", "فرهنگستان زبان و ادب فارسی"),
            mk(1, "https://ams.ac.ir/", "ams.ac.ir", "فرهنگستان علوم پزشکی"),
            mk(2, "https://digiato.com/", "digiato.com", "دیجیاتو - اخبار فناوری"),
        ]);
        let apll = &ix.docs()[0];
        let digiato = &ix.docs()[2];
        assert!(!ix.brand_match_in_corpus(apll, &tokenize("فرهنگستان")));
        assert!(ix.brand_match_in_corpus(digiato, &tokenize("دیجیاتو")));
        assert!(ix.brand_match_in_corpus(digiato, &tokenize("digiato")));
        assert!(!sitelinks_eligible(apll, &tokenize("فرهنگستان علوم پزشکی")));
    }

    #[test]
    fn or_fallback_not_empty() {
        let ix = idx();
        // پایتون only in doc0, هوش only in doc1 -> AND empty, fallback must return both-ish
        let hits = ix.search("پایتون هوش", 5);
        assert!(!hits.is_empty());
    }

    #[test]
    fn operators_phrase_exclude_intitle_site_anywhere() {
        let ix = idx();
        // Quoted phrase must be contiguous.
        let ph = ix.search("\"هوش مصنوعی\"", 10);
        assert!(!ph.is_empty());
        let phrase = tokenize("هوش مصنوعی");
        assert!(ph.iter().all(|(i, _)| doc_matches_phrases(&ix.docs()[*i], &[phrase.clone()])));
        let none = ix.search("\"مصنوعی هوش\"", 10);
        assert!(none.is_empty(), "{none:?}");

        // Exclusion removes the matching doc from a query that would find it.
        let all = ix.search("پایتون", 10);
        let without = ix.search("پایتون -آموزش", 10);
        assert!(
            all.iter().any(|(i, _)| ix.docs()[*i].url.contains("python-tutorial")),
            "{all:?}"
        );
        assert!(
            without.iter().all(|(i, _)| !ix.docs()[*i].url.contains("python-tutorial")),
            "{without:?}"
        );

        // intitle restricts to title matches.
        let it = ix.search("intitle:پایتون", 10);
        assert!(!it.is_empty());
        assert!(it.iter().all(|(i, _)| ix.docs()[*i].title.contains("پایتون")), "{it:?}");

        // site: works anywhere in the query, not only leading.
        let s = ix.search("هوش site:example.org", 5);
        assert!(!s.is_empty());
        assert!(s.iter().all(|(i, _)| ix.docs()[*i].domain == "example.org"));
    }

    #[test]
    fn did_you_mean_fixes_typo() {
        let ix = idx();
        let fixed = ix.correct_query("پایتونن").expect("typo should be corrected");
        assert!(fixed.contains("پایتون"), "{fixed}");
        assert!(!ix.search(&fixed, 5).is_empty());
        assert!(ix.correct_query("پایتون").is_none());
        assert!(ix.correct_query("هوش").is_none());
    }

    #[test]
    fn related_searches_from_top_results() {
        let ix = idx();
        let rel = ix.related_searches("هوش مصنوعی", 5);
        assert!(!rel.is_empty(), "expected related themes");
        for r in &rel {
            let toks = tokenize(r);
            assert!(
                !toks.iter().any(|t| t == "هوش" || t == "مصنوعی"),
                "query words must be excluded: {rel:?}"
            );
        }
        assert!(rel.iter().any(|r| r == "آینده"), "{rel:?}");
        assert!(ix.related_searches("", 5).is_empty());
    }

    #[test]
    fn snippet_for_matches_make_snippet_on_demo_corpus() {
        let ix = idx();
        for (pos, doc) in ix.docs().iter().enumerate() {
            for q in ["پایتون", "هوش مصنوعی", "Rust", "ناموجود"] {
                let terms = tokenize(q);
                let fast = ix.snippet_for(pos, &terms);
                let slow = make_snippet(doc, &terms);
                assert!(!fast.is_empty(), "empty snippet for {} ({q})", doc.url);
                // Same passage choice: matched terms and ellipses line up.
                assert_eq!(fast.contains("<mark>"), slow.contains("<mark>"), "{} {q}: {fast} vs {slow}", doc.url);
            }
        }
    }

    #[test]
    fn phrase_completion_suggestions() {
        let ix = idx();
        let s = ix.suggest("هوش مص", 8);
        assert!(s.iter().any(|x| x.starts_with("هوش مصنوعی")), "{s:?}");
        let s2 = ix.suggest("آموزش پای", 8);
        assert!(s2.iter().any(|x| x.contains("پایتون")), "{s2:?}");
    }

    #[test]
    fn title_coverage_proximity_and_diversity() {
        let mk = |id: usize, domain: &str, url: &str, title: &str, body: &str| Doc {
            id,
            url: url.to_string(),
            domain: domain.to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".to_string(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let filler = "این متن درباره موضوعات گوناگون و روزمره است و کلمات پرکننده زیادی دارد ";
        let docs = vec![
            // Tight proximity: both terms adjacent.
            mk(0, "p.com", "https://p.com/tight", "پایتون بررسی جامع", "آموزش پایتون در اینجا آمده است."),
            // Same terms far apart in one field stream.
            mk(1, "p.com", "https://p.com/far", "پایتون بررسی جامع", &format!("آموزش {} پایتون", filler.repeat(6))),
            // Title covers both terms; body identical to the tight doc, so
            // the title-coverage/full-title boost must put it ahead.
            mk(2, "t.com", "https://t.com/title", "آموزش پایتون", "آموزش پایتون در اینجا آمده است."),
        ];
        let ix = Index::from_docs(docs);
        let terms = tokenize("آموزش پایتون");
        let tight = ix.proximity_bonus(0, &terms, 2.0);
        let far = ix.proximity_bonus(1, &terms, 2.0);
        assert!(tight > far && far >= 0.0, "tight={tight} far={far}");
        let hits = ix.search("آموزش پایتون", 5);
        assert_eq!(hits[0].0, 2, "full-title doc should rank first: {hits:?}");
        assert!(hits.iter().position(|(i, _)| *i == 0) < hits.iter().position(|(i, _)| *i == 1), "{hits:?}");

        // Domain diversity: five a.com docs, two b.com, two c.com.
        let mut docs = Vec::new();
        let mut id = 0;
        for (dom, n) in [("a.com", 5), ("b.com", 2), ("c.com", 2)] {
            for k in 0..n {
                docs.push(mk(id, dom, &format!("https://{dom}/p{k}"), "خبر فناوری", "خبر فناوری امروز"));
                id += 1;
            }
        }
        let ix = Index::from_docs(docs);
        let top5 = ix.search("خبر فناوری", 5);
        // Near-duplicate suppression collapses identical same-site pages, so
        // only the three distinct domain/title groups survive.
        assert_eq!(top5.len(), 3, "{top5:?}");
        let got: Vec<&str> = top5.iter().map(|(i, _)| ix.docs()[*i].domain.as_str()).collect();
        let cnt = |d: &str| got.iter().filter(|x| **x == d).count();
        assert!(cnt("a.com") <= 2 && cnt("b.com") <= 2 && cnt("c.com") <= 2, "diverse top5: {got:?}");
        assert!(cnt("a.com") > 0 && cnt("b.com") > 0 && cnt("c.com") > 0, "diverse top5: {got:?}");
        assert_eq!(cnt("a.com") + cnt("b.com") + cnt("c.com"), 3, "diverse top5: {got:?}");
        // Site-filtered queries return all docs from the requested domain.
        let site = ix.search("site:a.com خبر", 10);
        assert_eq!(site.len(), 5, "{site:?}");
    }

    #[test]
    fn semantic_intent_filtering() {
        let mk = |id: usize, domain: &str, title: &str, meta: &str, body: &str| Doc {
            id,
            url: format!("https://{domain}/p{id}"),
            domain: domain.to_string(),
            title: title.to_string(),
            meta_desc: meta.to_string(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".to_string(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let docs = vec![
            mk(0, "yasdl.com", "دانلود نرم افزار و بازی", "", "دانلود رایگان برنامه های اندروید"),
            mk(1, "cafebazaar.ir", "دانلود برنامه دیوار جدید (Divar)", "", "دانلود و نصب اپلیکیشن دیوار"),
            mk(2, "news.ir", "آخرین اخبار روز", "", "امروز دیوار بزرگی در خیابان فرو ریخت"),
            mk(3, "divar.ir", "دیوار: بزرگترین سایت نیازمندی", "", "خرید و فروش کالا"),
            mk(4, "parspack.com", "خرید سرور مجازی ارزان", "", "خرید VPS ارزان با تخفیف و قیمت مناسب"),
            mk(5, "flight.ir", "خرید بلیط هواپیما ارزان", "", "خرید بلیت ارزان و تخفیف ویژه سفر"),
        ];
        let ix = Index::from_docs(docs);
        let hits: Vec<(usize, String, f64)> = ix
            .search("دانلود دیوار", 10)
            .into_iter()
            .map(|(i, s)| (i, ix.docs()[i].domain.clone(), s))
            .collect();
        assert_eq!(hits[0].1, "cafebazaar.ir", "brand download page first: {hits:?}");
        assert!(hits.iter().all(|(i, _, _)| *i != 0), "download-only page excluded: {hits:?}");
        assert!(hits.iter().any(|(i, _, _)| *i == 3), "divar homepage should match subject: {hits:?}");

        let vps: Vec<String> = ix
            .search("خرید vps ارزان", 10)
            .into_iter()
            .map(|(i, _)| ix.docs()[i].domain.clone())
            .collect();
        assert!(vps.contains(&"parspack.com".to_string()), "vps page present: {vps:?}");
        assert!(!vps.contains(&"flight.ir".to_string()), "cheap-purchase-only page excluded: {vps:?}");
    }

    #[test]
    fn learned_associations_boost_related_docs() {
        let mk = |id: usize, domain: &str, title: &str, body: &str| Doc {
            id,
            url: format!("https://{domain}/p{id}"),
            domain: domain.to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".to_string(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let docs = vec![
            mk(0, "a.com", "دیوار نیازمندی خرید", "دیوار نیازمندی خرید و فروش"),
            mk(1, "b.com", "دیوار نیازمندی خودرو", "دیوار نیازمندی خودرو و فروش"),
            mk(2, "c.com", "دیوار نیازمندی املاک", "دیوار نیازمندی املاک و فروش"),
            // Same field lengths, but only the generic subject word: should
            // rank below the docs that also contain the learned related term.
            mk(3, "d.com", "دیوار خریدار تست", "دیوار خریدار تست و فروش"),
        ];
        let ix = Index::from_docs(docs);
        assert!(ix.learned_edge_count() > 0, "model should learn edges");
        assert!(
            ix.learned_related("دیوار").iter().any(|(t, _)| t == "نیازمندی"),
            "{:?}",
            ix.learned_related("دیوار")
        );
        let hits = ix.search("دیوار", 10);
        assert_eq!(hits.len(), 4, "{hits:?}");
        assert_ne!(ix.docs()[hits[0].0].domain, "d.com", "learned expansion should boost related docs: {hits:?}");
        assert_eq!(ix.docs()[hits.last().unwrap().0].domain, "d.com", "{hits:?}");
    }

    #[test]
    fn freshness_and_quality_signals() {
        assert_eq!(parse_date_days("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_date_days("2026-12-21"), parse_date_days("2026-12-21T10:00:00+03:30"));
        assert!(parse_date_days("not a date").is_none());
        // A far-future publish date clamps age to 0 (same branch as fresh news).
        let fresh_date = "2099-01-01".to_string();
        let mk = |id: usize, domain: &str, title: &str, body: &str, date: &str| Doc {
            id,
            url: format!("https://{domain}/p{id}"),
            domain: domain.to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".to_string(),
            published_at: date.to_string(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let rich = mk(0, "rich.com", "اخبار فناوری ایران", "اخبار فناوری امروز درباره هوش مصنوعی و فناوری", &fresh_date);
        let stale = mk(1, "stale.com", "اخبار فناوری ایران", "اخبار فناوری امروز درباره هوش مصنوعی و فناوری", "2001-01-01");
        assert!(doc_quality(&rich) > doc_quality(&mk(2, "thin.com", "", "", "")));
        assert!(freshness_intent(&["اخبار".to_string()]));
        assert!(!freshness_intent(&["پایتون".to_string()]));
        let ix = Index::from_docs(vec![stale, rich]);
        assert_eq!(ix.docs()[ix.search("اخبار فناوری", 10)[0].0].domain, "rich.com");
    }

    #[test]
    fn host_label_brand_and_title_phrase_ranking() {
        let mk = |id: usize, domain: &str, title: &str, body: &str| Doc {
            id,
            url: format!("https://{domain}/"),
            domain: domain.to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".to_string(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        // Brand token only lives in the host label, never in the page text.
        let docs = vec![
            mk(0, "uca.ac.ir", "دانشگاه آزاد", "صفحه اصلی دانشگاه"),
            mk(1, "example.com", "دانشگاه آزاد", "uca is also mentioned in body"),
            mk(2, "gov.kr.ir", "خانه", "استانداری کرمان"),
            mk(3, "tarhreg.behdasht.gov.ir", "سامانه طرح", "اطلاعات"),
            mk(4, "books.ac.ir", "سامانه مدیریت انتشارات", "معرفی"),
            mk(5, "other.com", "معرفی", "سامانه مدیریت در متن"),
        ];
        let ix = Index::from_docs(docs);
        assert_eq!(ix.docs()[ix.search("uca", 5)[0].0].domain, "uca.ac.ir");
        assert_eq!(ix.docs()[ix.search("gov", 5)[0].0].domain, "gov.kr.ir");
        // Exact title phrase beats body-only matches for 2-term content queries.
        assert_eq!(
            ix.docs()[ix.search("سامانه مدیریت", 5)[0].0].domain,
            "books.ac.ir"
        );
    }

    #[test]
    fn extra_query_operators_filters() {
        let mk = |id: usize, domain: &str, url: &str, lang: &str, date: &str, body: &str| Doc {
            id,
            url: url.to_string(),
            domain: domain.to_string(),
            title: "خبر فناوری".to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: lang.to_string(),
            published_at: date.to_string(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let docs = vec![
            mk(0, "news.example.com", "https://news.example.com/2026/tech/ai-story", "fa", "2026-11-01", "خبر فناوری هوش مصنوعی"),
            mk(1, "blog.other.org", "https://blog.other.org/post/2025/old", "en", "2025-01-01", "خبر فناوری قدیمی"),
            mk(2, "docs.example.ir", "https://docs.example.ir/api/guide.pdf", "fa", "2026-12-10", "خبر فناوری گزارش"),
        ];
        let ix = Index::from_docs(docs);
        // site: includes subdomains.
        let s = ix.search("site:example.com خبر", 10);
        assert_eq!(s.len(), 1);
        assert_eq!(ix.docs()[s[0].0].id, 0);
        // -site: excludes a domain.
        let ex = ix.search("خبر -site:other.org", 10);
        assert!(ex.iter().all(|(p, _)| ix.docs()[*p].domain != "blog.other.org"));
        // inurl: path substring.
        let iu = ix.search("inurl:ai-story خبر", 10);
        assert_eq!(iu.len(), 1);
        assert_eq!(ix.docs()[iu[0].0].id, 0);
        // filetype: extension match.
        let ft = ix.search("filetype:pdf خبر", 10);
        assert_eq!(ft.len(), 1);
        assert_eq!(ix.docs()[ft[0].0].id, 2);
        // lang: filter.
        let lg = ix.search("lang:en خبر", 10);
        assert_eq!(lg.len(), 1);
        assert_eq!(ix.docs()[lg[0].0].id, 1);
        // before:/after: date bounds.
        let af = ix.search("after:2026-01-01 خبر", 10);
        assert!(af.len() >= 2);
        assert!(af.iter().all(|(p, _)| ix.docs()[*p].published_at.as_str() >= "2026-01-01"));
        let bf = ix.search("before:2026-01-01 خبر", 10);
        assert_eq!(bf.len(), 1);
        assert_eq!(ix.docs()[bf[0].0].id, 1);
        let p = parse_query("title:خبر ext:pdf lang:fa since:2026-01-01 until:2027-01-01 inurl:guide domain:example.ir");
        assert_eq!(p.filetype.as_deref(), Some("pdf"));
        assert_eq!(p.lang.as_deref(), Some("fa"));
        assert!(p.before.is_some() && p.after.is_some());
        assert_eq!(p.site.as_deref(), Some("example.ir"));
        // Tokens from `inurl:` do not leak into scoring terms.
        assert!(scoring_terms(&p).iter().all(|t| t != "guide"));
    }

    #[test]
    fn lexicon_json_expansions_and_hot_swap() {
        // The old hard-coded table is now JSON-backed; curated seed entries
        // still expand queries and score because they count for coverage.
        let mk = |id: usize, domain: &str, title: &str, body: &str| Doc {
            id,
            url: format!("https://{domain}/{id}"),
            domain: domain.to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".into(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let docs = vec![
            mk(0, "a.example", "دانشگاه شهید بهشتی", "دانشگاه شهید بهشتی دانشگاه"),
            mk(1, "b.example", "University of Shahid Beheshti", "university shahid beheshti"),
            mk(2, "c.example", "قیمت خودرو", "قیمت ماشین و خودرو"),
        ];
        let mut ix = Index::from_docs_with_lexicon(docs, Lexicon::seed());
        let hits = ix.search("دانشگاه", 10);
        assert_eq!(hits.len(), 2, "university translation should recall English doc: {hits:?}");
        let hits2 = ix.search("university", 10);
        assert!(hits2.len() >= 2, "reverse translation should recall Persian doc: {hits2:?}");
        // Live lexicon growth is reflected after set_lexicon without reindex.
        let mut lex = Lexicon::seed();
        lex.merge_entry(
            "شهید بهشتی",
            &crate::lexicon::LexEntry {
                translations: vec!["shahid beheshti".into()],
                synonyms: vec!["س بی یو".into()],
                related: vec!["دانشجو".into()],
                meaning: "دانشگاه در تهران".into(),
                topic: "آموزش".into(),
                source: "test".into(),
            },
        );
        ix.set_lexicon(lex);
        assert!(ix.lexicon().get("شهید بهشتی").is_some());
        let rel = ix.related_searches("قیمت خودرو", 5);
        assert!(!rel.is_empty());
    }


    #[test]
    fn topic_operator_and_doc_topic_filter() {
        let mk = |id: usize, domain: &str, title: &str, body: &str| Doc {
            id,
            url: format!("https://{domain}/{id}"),
            domain: domain.to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".into(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let docs = vec![
            mk(0, "tech.example", "موبایل جدید", "قیمت گوشی و موبایل"),
            mk(1, "edu.example", "دانشگاه تهران", "آموزش دانشگاه و کتاب"),
            mk(2, "car.example", "خودرو جدید", "قیمت خودرو و ماشین"),
        ];
        let ix = Index::from_docs_with_lexicon(docs, Lexicon::seed());
        let hits = ix.search("topic:آموزش دانشگاه", 10);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(ix.docs()[hits[0].0].domain, "edu.example");
        assert_eq!(ix.doc_topic(hits[0].0), "آموزش");
        let all = ix.search("قیمت", 10);
        assert!(!all.is_empty());
        let intel = ix.analyze_query("خرید گوشی موبایل");
        assert_eq!(intel.topic, "فناوری");
    }

    #[test]
    fn news_section_classifier_accepts_articles_and_rejects_listings() {
        let doc = |url: &str, domain: &str, title: &str, published: &str| Doc {
            id: 0,
            url: url.into(),
            domain: domain.into(),
            title: title.into(),
            meta_desc: String::new(),
            headings: String::new(),
            body: "متن کامل گزارش خبری درباره رویداد تازه ".repeat(12),
            lang: "fa".into(),
            published_at: published.into(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        // Real news article on a news domain.
        assert!(is_news_doc(&doc(
            "https://digiato.com/iran-technology-news/rightel-revenue-traffic-growth",
            "digiato.com",
            "مدیرعامل رایتل از رشد ۶۷ درصدی درآمد و ترافیک شبکه خبر داد",
            "2026-12-20",
        )));
        // Numbered news agency article.
        assert!(is_news_doc(&doc(
            "https://khabaronline.ir/news/2291377",
            "khabaronline.ir",
            "جزئیات تازه از مذاکرات اقتصادی امروز",
            "2026-11-04",
        )));
        // Topic/listing/homepage/wiki pages are never news.
        assert!(!is_news_doc(&doc(
            "https://digiato.com/topic/car",
            "digiato.com",
            "خودرو - معرفی و بررسی و اخبار خودرو",
            "",
        )));
        assert!(!is_news_doc(&doc(
            "https://mehrnews.com/",
            "mehrnews.com",
            "خبرگزاری مهر | اخبار ایران و جهان",
            "2026-12-21",
        )));
        assert!(!is_news_doc(&doc(
            "https://fa.wikipedia.org/wiki/%D8%AA%D8%A7%D8%B1%DB%8C%D8%AE%DA%86%D9%87_%DB%8C%D9%88%D8%AA%DB%8C%D9%88%D8%A8",
            "fa.wikipedia.org",
            "تاریخچه یوتیوب - ویکی‌پدیا، دانشنامهٔ آزاد",
            "",
        )));
        assert!(!is_news_doc(&doc(
            "https://tabnak.ir/archive",
            "tabnak.ir",
            "آرشیو مطالب | تابناک",
            "2026-12-21",
        )));
        // Non-news site topic page.
        assert!(!is_news_doc(&doc(
            "https://mag.cafebazaar.ir/lists/most-popular-apps-web",
            "mag.cafebazaar.ir",
            "محبوب ترین برنامه های بازار | دانلود برنامه اندروید | بازار",
            "",
        )));
    }

    #[test]
    fn full_question_query_does_not_emit_word_mutation_suggestions() {
        let mk = |id: usize, domain: &str, title: &str, body: &str| Doc {
            id,
            url: format!("https://{domain}/{id}"),
            domain: domain.to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".into(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let docs = vec![
            mk(0, "a.example", "هوش مصنوعی", "هوش مصنوعی و کاربردهای آن"),
            mk(1, "b.example", "چیستان‌های فارسی", "چیستان و معما"),
        ];
        let ix = Index::from_docs_with_lexicon(docs, Lexicon::seed());
        let sugs = ix.suggest("ماینکرفت چیست؟", 6);
        assert!(sugs.is_empty(), "question query must not suggest word mutations: {sugs:?}");
        let phrase = ix.suggest("هوش مص", 5);
        assert!(phrase.iter().any(|s| s.contains("هوش مصنوعی")), "{phrase:?}");
    }

    #[test]
    fn definition_question_prefers_defining_article_over_shop_page() {
        let mk = |id: usize, domain: &str, url: &str, title: &str, body: &str| Doc {
            id,
            url: url.into(),
            domain: domain.into(),
            title: title.into(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.into(),
            lang: "fa".into(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let docs = vec![
            mk(0, "shop.ir", "https://shop.ir/p", "قیمت پایتون امروز", "پایتون را ارزان بخرید. پایتون پایتون"),
            mk(1, "wiki.ir", "https://wiki.ir/python", "پایتون (زبان برنامه‌نویسی)", "پایتون یک زبان برنامه‌نویسی تفسیری و سطح بالا است که برای توسعه وب استفاده می‌شود."),
            mk(2, "blog.ir", "https://blog.ir/t", "پایتون در وب", "در این مطلب درباره پایتون و کاربردهای آن در وب صحبت می‌کنیم."),
        ];
        let ix = Index::from_docs(docs);
        let hits = ix.search("پایتون چیست", 5);
        assert!(!hits.is_empty());
        assert_eq!(ix.docs()[hits[0].0].domain, "wiki.ir", "{hits:?}");
    }

    #[test]
    fn howto_query_prefers_tutorial_titles_and_topic_queries_are_not_navigational() {
        let mk = |id: usize, domain: &str, url: &str, title: &str, body: &str| Doc {
            id,
            url: url.into(),
            domain: domain.into(),
            title: title.into(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.into(),
            lang: "fa".into(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let docs = vec![
            mk(0, "news.ir", "https://news.ir/a", "خبر پایتون در بازار", "پایتون پایتون پایتون"),
            mk(1, "edu.ir", "https://edu.ir/tutorial", "آموزش پایتون از صفر تا پیشرفته", "در این راهنمای گام به گام پایتون را یاد بگیرید. پایتون زبان برنامه‌نویسی است."),
            mk(2, "shop.ir", "https://shop.ir/course", "دوره پایتون", "آموزش پایتون با پروژه"),
        ];
        let ix = Index::from_docs(docs);
        let hits = ix.search("آموزش پایتون", 5);
        assert!(!hits.is_empty());
        assert_eq!(ix.docs()[hits[0].0].domain, "edu.ir", "{hits:?}");
        let intel = query_intel::detect_intent(&["پایتون".to_string(), "چطور".to_string()]);
        assert_eq!(intel, query_intel::Intent::HowTo);
        let intent2 = query_intel::detect_intent(&["پایتون".to_string(), "چیست".to_string()]);
        assert_eq!(intent2, query_intel::Intent::Definition);
    }

    #[test]
    fn add_docs_incrementally_indexes_searchable_pages_and_skips_duplicates() {
        let mk = |id: usize, domain: &str, url: &str, title: &str, body: &str| Doc {
            id,
            url: url.into(),
            domain: domain.into(),
            title: title.into(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.into(),
            lang: "fa".into(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let mut ix = Index::from_docs(vec![mk(
            0,
            "shop.ir",
            "https://shop.ir/p",
            "قیمت پایتون",
            "پایتون را ارزان بخرید",
        )]);
        assert!(ix.search("steam", 5).is_empty());
        let added = ix.add_docs(vec![
            mk(
                99,
                "store.example",
                "https://store.example/steam",
                "Steam — بازی‌های رایانه‌ای",
                "استیم یک سکوی توزیع دیجیتال بازی است",
            ),
            // Duplicate URL must be skipped.
            mk(
                100,
                "store.example",
                "https://store.example/steam/",
                "Steam duplicate",
                "بازی",
            ),
        ]);
        assert_eq!(added.len(), 1);
        assert_eq!(ix.len(), 2);
        let hits = ix.search("steam", 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(ix.docs()[hits[0].0].url, "https://store.example/steam");
        assert!(ix.docs()[hits[0].0].id >= 1);
        assert_eq!(ix.title_tokens.len(), 2);
        assert_eq!(ix.sentences.len(), 2);
        assert_eq!(ix.doc_tokens.len(), 2);
        assert_eq!(ix.gram_tf.len(), 2);
        assert_eq!(ix.gram_norms.len(), 2);
        assert_eq!(ix.host_labels.len(), 2);
        assert!(ix.host_labels[1].iter().any(|l| l == "store"));
        assert_eq!(ix.authority.len(), 2);
        assert_eq!(ix.low_value.len(), 2);
        assert!(ix.title_tokens[1].iter().any(|t| t == "steam"));
        assert!(ix.title_phrases.iter().any(|(p, _)| p.contains("steam")));
        // Already indexed URL adds nothing.
        assert!(ix
            .add_docs(vec![mk(
                101,
                "store.example",
                "https://store.example/steam",
                "Steam again",
                "بازی"
            )])
            .is_empty());
    }

    #[test]
    fn search_safe_filters_classifier_unsafe_docs_and_add_docs_tags_them() {
        let mk = |id: usize, domain: &str, url: &str, title: &str, body: &str| Doc {
            id,
            url: url.into(),
            domain: domain.into(),
            title: title.into(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.into(),
            lang: "fa".into(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        };
        let mut ix = Index::from_docs(vec![mk(
            0,
            "safe.ir",
            "https://safe.ir/page",
            "آموزش پایتون",
            "پایتون یک زبان برنامه نویسی است",
        )]);
        let docs = ix.docs();
        assert!(!docs[0].unsafe_flag);
        // Unsafe document added incrementally is flagged by the classifier.
        let added = ix.add_docs(vec![mk(
            1,
            "adult.example",
            "https://adult.example/video",
            "فیلم سکس خارجی",
            "پورنوگرافی و سکس",
        )]);
        assert_eq!(added.len(), 1);
        let unsafe_pos = ix.docs().iter().position(|d| d.url.contains("adult.example")).unwrap();
        assert!(ix.docs()[unsafe_pos].unsafe_flag);
        // Matching shared term "فیلم"/"سکس": use the unsafe title word that
        // only exists on the adult page.
        let open = ix.search_safe("سکس", 5, false);
        assert!(open.iter().any(|(p, _)| *p == unsafe_pos));
        assert!(ix.search_safe("سکس", 5, true).is_empty());
        // The safe document remains searchable with Safe Search on.
        let safe = ix.search_safe("پایتون", 5, true);
        assert!(!safe.is_empty());
        assert_eq!(ix.search_safe("پایتون", 5, false).len(), safe.len());
    }

    #[test]
    fn date_operators_are_case_insensitive_with_persian_digits() {
        let q = parse_query("BEFORE:۱۴۰۳-۰۱-۰۱ SINCE:2024-01-01");
        assert_eq!(q.before, parse_date_days("1403-01-01"));
        assert_eq!(q.after, parse_date_days("2024-01-01"));
    }

    #[test]
    fn site_operator_ignores_path_suffix() {
        let q = parse_query("site:fa.wikipedia.org/wiki/AI -site:example.com/spam");
        assert_eq!(q.site.as_deref(), Some("fa.wikipedia.org"));
        assert_eq!(q.excluded_sites, vec!["example.com".to_string()]);
    }

    #[test]
    fn freshness_intent_tracks_recent_years() {
        let year = current_year().to_string();
        assert!(freshness_intent(&[year]));
        assert!(freshness_intent(&[(current_year() + 1).to_string()]));
        assert!(!freshness_intent(&["1999".into()]));
        assert!(freshness_intent(&["اخبار".into()]));
    }
}
