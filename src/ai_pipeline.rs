//! Search-agent pipeline: query understanding, planning, multi-query
//! retrieval, passage scoring, reranking, adaptive refinement and
//! sufficiency gating for Begard AI Overview and AI Mode.
//!
//! This is the deterministic "retriever" half of the agent. It only reads the
//! local Begard index (`Index`), never the network. The LLM receives the
//! ranked passages with stable `[n]` source numbers and may request focused
//! follow-up searches through the `search_begard` tool.

use crate::index::{is_homepage, is_low_value_doc, is_news_doc, Index};
use crate::query_intel::{self, QueryIntel};
use crate::tokenizer::{is_stopword, tokenize};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedQuery {
    pub query: String,
    /// `original`, `core`, `comparison`, `compound`, `intent`, `refine`, ...
    pub role: String,
    pub weight: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchPlan {
    pub original: String,
    pub effective_query: String,
    pub language: String,
    /// definition | howto | comparison | news | list | factual | general
    pub intent: String,
    pub topic: String,
    pub key_terms: Vec<String>,
    pub queries: Vec<PlannedQuery>,
    pub follow_up: bool,
    pub navigational: bool,
}

#[derive(Debug, Clone)]
pub struct Passage {
    pub pos: usize,
    pub relevance: f64,
    pub coverage: f64,
    pub title_cov: f64,
    pub host_cov: f64,
    pub home: bool,
    pub host_depth: u8,
    pub retrieval: f64,
}

#[derive(Debug, Clone)]
pub struct AgentRetrieval {
    pub plan: SearchPlan,
    pub passages: Vec<Passage>,
    pub sufficient: bool,
    pub confidence: f64,
    pub rounds: usize,
    pub candidates: usize,
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    pos: usize,
    retrieval: f64,
}

fn flat(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Collapse runs of repeated ASCII letters so transliterations like
/// `bazar`/`bazaar` (بازار) meet the domain label `cafebazaar`.
fn collapse_repeats(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev = '\0';
    for c in s.chars() {
        if c != prev {
            out.push(c);
        }
        prev = c;
    }
    out
}

/// Whether a query term names this host label, directly or through Persian
/// transliteration (`بازار` → bazar → cafebazaar).
fn term_in_host(host_flat: &str, term: &str) -> bool {
    let t = flat(term);
    if t.is_empty() {
        return false;
    }
    if host_flat.contains(&t) {
        return true;
    }
    let tr: String = query_intel::transliterate_fa(term)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if !tr.is_empty() && host_flat.contains(&tr) {
        return true;
    }
    let host_c = collapse_repeats(host_flat);
    (host_c.contains(&collapse_repeats(&t)))
        || (!tr.is_empty() && host_c.contains(&collapse_repeats(&tr)))
}

const EXTRA_STOP: &[&str] = &[
    // Persian question / instruction / qualifier words
    "چیست", "چیه", "کیست", "چطوری", "چگونه", "چطور", "تعریف", "معنی", "یعنی",
    "بهترین", "آموزش", "یاد", "بگیرم", "بگیر", "کن", "کنم", "کنید", "بکن",
    "بده", "بدهید", "بگو", "بگویید", "مقایسه", "تفاوت", "لیست", "فهرست",
    "توضیح", "شرح", "معرفی", "بنویس", "بفرست", "کنار", "بگذار",
    "آخرین", "امروز", "جدید", "چند", "کجا", "کدام", "آیا", "است", "هست",
    "نیست", "بود", "شد", "شود", "یک", "را", "رو", "در", "از", "به", "با",
    "برای", "و", "که", "این", "آن", "تا", "هم", "یا", "اما", "ولی", "می",
    "توضیح", "درباره", "مورد", "چه", "چی", "کی", "چرا", "کسی", "چیز",
    // English
    "what", "is", "are", "the", "a", "an", "how", "why", "which", "who",
    "when", "where", "to", "of", "in", "for", "and", "or", "does", "do", "can",
    "about", "tell", "me", "please", "explain", "define", "definition",
    "meaning", "best", "top", "list", "compare", "comparison", "difference",
    "vs", "versus", "latest", "news", "today", "new", "guide", "tutorial",
    "learn", "learning", "give", "show", "find", "more", "continue", "summary",
    "summarize", "i", "my", "it", "this", "that", "with", "on", "from", "by",
    "as", "be", "was", "were", "will", "would", "should", "could", "have",
    "has", "not", "no", "use", "using", "used",
];

fn is_intent_term(t: &str) -> bool {
    matches!(
        t,
        "دانلود" | "download" | "آموزش" | "یادگیری" | "خرید" | "قیمت" | "هزینه"
            | "بهترین" | "توضیح" | "شرح" | "معرفی" | "راهنما" | "نصب" | "install"
            | "apk" | "tutorial" | "guide" | "best" | "چیست" | "چیه"
    )
}

fn is_question_or_intent_token(t: &str) -> bool {
    is_stopword(t) || EXTRA_STOP.contains(&t) || t.chars().count() < 2
}

/// Content terms of the question, without question words, stopwords or
/// instruction/intent vocabulary. Falls back to all tokens so a query made
/// only of short words still retrieves something.
pub fn key_terms(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for t in tokenize(query) {
        if is_question_or_intent_token(&t) {
            continue;
        }
        if seen.insert(t.clone()) {
            out.push(t);
        }
    }
    if out.is_empty() {
        for t in tokenize(query) {
            if t.chars().count() >= 2 && seen.insert(t.clone()) {
                out.push(t);
            }
        }
    }
    out
}

pub fn contextualize_query(raw: &str, history: &[(String, String)]) -> (String, bool) {
    let q = raw.trim();
    if q.is_empty() || history.is_empty() || !q.chars().any(|c| c.is_alphanumeric()) {
        return (q.to_string(), false);
    }
    let low = q.to_lowercase();
    let followup_words = [
        "ادامه", "بیشتر", "مقایسه", "خلاصه", "توضیح", "چرا", "چطور", "چگونه",
        "continue", "more", "compare", "summary", "summarize", "why", "how",
        "explain", "elaborate", "difference",
    ];
    let word_count = q.split_whitespace().count();
    let follow_up = word_count <= 4
        && (followup_words.iter().any(|k| low.contains(k))
            || word_count <= 2 && !low.contains('؟') && !low.contains('?'));
    if !follow_up {
        return (q.to_string(), false);
    }
    if let Some((_, prev)) = history.iter().rev().find(|(role, _)| role == "user") {
        let prev = prev.trim();
        if !prev.is_empty() && prev != q && prev.chars().count() <= 220 {
            return (format!("{prev} {q}"), true);
        }
    }
    (q.to_string(), false)
}

fn classify_intent(q: &str, intel: &QueryIntel) -> String {
    let low = q.to_lowercase();
    let has = |keys: &[&str]| keys.iter().any(|k| low.contains(k));
    if has(&[
        "چیست", "چیه", "تعریف", "معنی", "یعنی", "کیست", "what is", "what are",
        "define", "definition", "meaning", "who is",
    ]) {
        return "definition".into();
    }
    if has(&[
        "مقایسه", "تفاوت", "کدام بهتر", "بهتر است", " vs ", "versus", "compare",
        "comparison", "difference", "better",
    ]) {
        return "comparison".into();
    }
    if has(&[
        "چطور", "چگونه", "چطوری", "آموزش", "راهنما", "مراحل", "how to", "tutorial",
        "guide", "steps",
    ]) {
        return "howto".into();
    }
    if has(&["دانلود", "download", "نصب", "install", "apk"]) {
        return "download".into();
    }
    if has(&["اخبار", "خبر", "آخرین", "امروز", "latest", "news", "today"]) {
        return "news".into();
    }
    if has(&["لیست", "فهرست", "بهترین", "top ", "list of", "best "]) {
        return "list".into();
    }
    match intel.intent {
        Some(query_intel::Intent::Definition) => "definition".into(),
        Some(query_intel::Intent::HowTo) => "howto".into(),
        Some(query_intel::Intent::News) => "news".into(),
        _ if intel.is_question => "factual".into(),
        _ => "general".into(),
    }
}

fn add_query(
    queries: &mut Vec<PlannedQuery>,
    seen: &mut HashSet<String>,
    raw: &str,
    role: &str,
    weight: f64,
) {
    let q = collapse_ws(raw.trim());
    if q.is_empty() {
        return;
    }
    let key = q.to_lowercase();
    if key.chars().count() < 2 || !seen.insert(key) {
        return;
    }
    queries.push(PlannedQuery {
        query: q,
        role: role.into(),
        weight,
    });
}

fn split_queries_for_plan(
    effective: &str,
    intent: &str,
    intents: &QueryIntel,
    terms: &[String],
) -> Vec<PlannedQuery> {
    let mut queries = Vec::new();
    let mut seen = HashSet::new();
    add_query(&mut queries, &mut seen, effective, "original", 1.0);
    let core = terms.join(" ");
    if !core.is_empty() {
        add_query(&mut queries, &mut seen, &core, "core", 0.96);
    }
    // Strip intent words (دانلود/آموزش/بهترین…) so the bare subject is
    // searched too: «دانلود بازار» also searches «بازار» and reaches the
    // brand's own homepage instead of only download-list articles.
    let subject = terms
        .iter()
        .filter(|t| !is_intent_term(t))
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    if !subject.is_empty() && subject != core {
        add_query(&mut queries, &mut seen, &subject, "subject", 0.94);
    }
    let low = effective.to_lowercase();
    let original_len = effective.split_whitespace().count();

    if intent == "comparison" {
        for delim in [" vs ", " versus ", " یا ", " compare ", " مقایسه "] {
            if let Some(pos) = low.find(delim) {
                let left = effective[..pos].trim();
                let right = effective[pos + delim.len()..].trim();
                let lk = key_terms(left).join(" ");
                let rk = key_terms(right).join(" ");
                add_query(&mut queries, &mut seen, &lk, "comparison", 0.78);
                add_query(&mut queries, &mut seen, &rk, "comparison", 0.78);
                break;
            }
        }
    }

    // Compound question: split on " و " / " and " when both sides carry
    // content words and the query is long enough to be two questions.
    if original_len >= 5 {
        for delim in [" و ", " and "] {
            let parts: Vec<&str> = effective.split(delim).collect();
            if parts.len() == 2 {
                let lk = key_terms(parts[0]).join(" ");
                let rk = key_terms(parts[1]).join(" ");
                if !lk.is_empty() && !rk.is_empty() && lk != rk {
                    add_query(&mut queries, &mut seen, &lk, "compound", 0.68);
                    add_query(&mut queries, &mut seen, &rk, "compound", 0.68);
                }
                break;
            }
        }
    }

    if intent == "howto" && !core.is_empty() && !low.contains("آموزش") && !low.contains("tutorial") {
        if intents.lang == "en" {
            add_query(&mut queries, &mut seen, &format!("{core} tutorial"), "intent", 0.8);
        } else {
            add_query(&mut queries, &mut seen, &format!("آموزش {core}"), "intent", 0.82);
        }
    }
    queries
}

fn refinement_queries(idx: &Index, plan: &SearchPlan) -> Vec<PlannedQuery> {
    let mut extra = Vec::new();
    let mut seen: HashSet<String> = plan.queries.iter().map(|q| q.query.to_lowercase()).collect();
    let mut add = |raw: &str, role: &str, weight: f64| {
        let q = collapse_ws(raw.trim());
        if q.chars().count() < 2 || q.is_empty() {
            return;
        }
        if seen.insert(q.to_lowercase()) {
            extra.push(PlannedQuery {
                query: q,
                role: role.into(),
                weight,
            });
        }
    };
    let core = plan.key_terms.join(" ");
    if plan.key_terms.len() > 1 {
        add(&plan.key_terms[0], "refine", 0.62);
    }
    if plan.key_terms.len() > 2 {
        add(&plan.key_terms[..2].join(" "), "refine", 0.7);
    }
    if !core.is_empty() {
        if plan.intent == "definition" {
            if plan.language == "en" {
                add(&format!("{core} definition"), "refine", 0.62);
            } else {
                add(&format!("{core} تعریف"), "refine", 0.62);
            }
        } else if plan.intent == "howto" {
            if plan.language == "en" {
                add(&format!("{core} guide"), "refine", 0.66);
            } else {
                add(&format!("آموزش {core}"), "refine", 0.66);
            }
        }
    }
    // Use learned bilingual synonyms/translations only for a focused term
    // (never append long keyword soup).
    for term in plan.key_terms.iter().take(2) {
        if let Some(entry) = idx.lexicon().get(term) {
            if let Some(tr) = entry.translations.iter().find(|t| !t.trim().is_empty()) {
                add(tr, "translate", 0.6);
            }
        }
    }
    extra.truncate(4);
    extra
}

fn run_queries(
    idx: &Index,
    queries: &[PlannedQuery],
    candidates: &mut HashMap<usize, Candidate>,
    cap: usize,
    progress: Option<&(dyn Fn(&str, &str) + Send + Sync)>,
    safe_search: bool,
) {
    for pq in queries {
        if let Some(cb) = progress {
            cb(
                "searching",
                &format!("جستجوی «{}» در ایندکس…", crate::ai_agent::clean_text(&pq.query, 48)),
            );
        }
        let hits = idx.search_safe(&pq.query, cap, safe_search);
        for (rank, (pos, _raw_score)) in hits.into_iter().enumerate() {
            let quality = pq.weight / (1.0 + 0.11 * rank as f64);
            match candidates.get_mut(&pos) {
                Some(c) => {
                    if quality > c.retrieval {
                        c.retrieval = quality;
                    }
                }
                None => {
                    candidates.insert(
                        pos,
                        Candidate {
                            pos,
                            retrieval: quality,
                        },
                    );
                }
            }
        }
    }
}

fn score_candidate(idx: &Index, cand: &Candidate, plan: &SearchPlan) -> Option<Passage> {
    let doc = &idx.docs()[cand.pos];
    if is_low_value_doc(doc) {
        return None;
    }
    let host = doc.domain.trim_start_matches("www.").to_lowercase();
    let low_title = doc.title.to_lowercase();
    let title_flat = flat(&doc.title);
    let body_blob = format!("{} {} {}", doc.meta_desc, doc.headings, doc.body);
    let body_flat = flat(&body_blob);
    let host_flat = flat(&host);
    let low_blob = body_blob.to_lowercase();

    let path = reqwest::Url::parse(&doc.url)
        .map(|u| u.path().to_lowercase())
        .unwrap_or_default();
    let home = is_homepage(doc);
    let host_depth = host.split('.').filter(|x| !x.is_empty()).count().min(255) as u8;
    let listing = home
        || [
            "/topic/", "/tag/", "/tags/", "/category/", "/categories/", "/author/",
            "/archive", "/lists/", "/list/", "/search", "/forum/", "/cart", "/checkout",
            "/shop", "/store", "/product/",
        ]
        .iter()
        .any(|s| path.contains(s));
    // Homepages and listing/topic pages are navigation, not answers — except
    // for short navigational queries (e.g. «بازار» → cafebazaar.ir), where the
    // site's own homepage/list is exactly the intended destination.
    let subject_count = plan.key_terms.iter().filter(|t| !is_intent_term(t)).count();
    let destination = plan.navigational || (plan.intent == "download" && subject_count == 1);
    if listing && !destination {
        return None;
    }
    let body_len = doc.body.trim().chars().count();
    if body_len < 160 && doc.meta_desc.trim().chars().count() < 80 {
        return None;
    }
    if doc.title.trim().is_empty() {
        return None;
    }

    let n = plan.key_terms.len() as f64;
    let (mut t_hit, mut b_hit, mut h_hit) = (0.0, 0.0, 0.0);
    if n > 0.0 {
        for term in &plan.key_terms {
            let tf = flat(term);
            if tf.is_empty() {
                continue;
            }
            if title_flat.contains(&tf) {
                t_hit += 1.0;
            }
            if body_flat.contains(&tf) {
                b_hit += 1.0;
            }
            if tf.chars().count() >= 3 && term_in_host(&host_flat, term) {
                h_hit += 1.0;
            }
        }
    }
    let title_cov = if n > 0.0 { (t_hit / n).min(1.0) } else { 0.5 };
    let body_cov = if n > 0.0 { (b_hit / n).min(1.0) } else { 0.5 };
    let host_cov = if n > 0.0 { (h_hit / n).min(1.0) } else { 0.0 };
    let coverage = if n > 0.0 {
        (((title_cov.max(body_cov)) * 0.8 + title_cov.min(body_cov) * 0.2)
            .max(host_cov * 0.85))
            .min(1.0)
    } else {
        0.6
    };
    if n > 0.0 && coverage == 0.0 && cand.retrieval < 0.78 {
        return None;
    }
    // Multi-term questions need a real AND-like match on the subject terms, not
    // one generic word that happens to appear on a long unrelated page.
    let min_multi_cov = if n >= 3.0 { 0.48 } else if n >= 2.0 { 0.72 } else { 0.0 };
    if n >= 2.0 && plan.intent != "comparison" && coverage < min_multi_cov {
        return None;
    }

    let def_cue = [
        " است", " هست", "عبارت", "شاخه", "نوعی", "تعریف", "یعنی", "گفته می‌شود",
        "گفته می شود", "شناخته می‌شود", " is ", " refers", " means", "defined as",
        "stands for", "نامیده می",
    ]
    .iter()
    .any(|c| low_blob.contains(c) || low_title.contains(c));
    let how_cue = [
        "آموزش", "مرحله", "مراحل", "روش", "چگونه", "چطور", "مثال", "قدم",
        "tutorial", "guide", "how to", "steps", "example",
    ]
    .iter()
    .any(|c| low_blob.contains(c) || low_title.contains(c));

    // Answer fit per intent.
    let mut intent_fit: f64 = match plan.intent.as_str() {
        "definition" => {
            let mut f: f64 = 0.0;
            if host.contains("wikipedia.org") || host.ends_with(".edu") || host.ends_with(".gov") {
                f += 0.35;
            }
            if def_cue {
                f += 0.35;
            }
            if title_cov >= 0.5 {
                f += 0.2;
            }
            if !doc.title.contains('|') && !doc.title.contains(" - ") {
                f += 0.1;
            }
            f.min(1.0)
        }
        "howto" => {
            let mut f: f64 = 0.0;
            if how_cue {
                f += 0.55;
            }
            if title_cov >= 0.5 {
                f += 0.25;
            }
            if body_len >= 500 {
                f += 0.15;
            }
            f.min(1.0)
        }
        "news" => {
            if is_news_doc(doc) {
                0.92
            } else if !doc.published_at.trim().is_empty() {
                0.5
            } else {
                0.25
            }
        }
        "comparison" => (coverage * 0.8 + title_cov * 0.2).min(1.0),
        "download" => {
            let mut f: f64 = 0.0;
            if low_title.starts_with("دانلود") || low_title.starts_with("download")
                || low_title.contains(" دانلود ") || low_title.contains("download ")
            {
                f += 0.42;
            }
            if path.contains("/app/") || path.contains("/download") || path.contains("/apk") {
                f += 0.22;
            }
            if host.contains("cafebazaar")
                || host.contains("myket")
                || host.contains("google")
                || host.contains("apk")
                || host.contains("sibapp")
            {
                f += 0.18;
            }
            if host.contains("wikipedia.org") {
                f -= 0.25;
            }
            if title_cov >= 0.5 {
                f += 0.18;
            }
            f.clamp(0.0, 1.0)
        }
        "list" => (title_cov * 0.55 + coverage * 0.45).min(1.0),
        _ => (title_cov * 0.55 + coverage * 0.45).min(1.0),
    };

    let mut quality: f64 = 0.0;
    if !home {
        quality += 0.35;
    } else {
        quality -= 0.18;
    }
    if body_len >= 400 {
        quality += 0.18;
    }
    if body_len >= 1000 {
        quality += 0.10;
    }
    let title_len = doc.title.trim().chars().count();
    if (8..=180).contains(&title_len) {
        quality += 0.08;
    }
    if doc.meta_desc.trim().chars().count() >= 60 {
        quality += 0.06;
    }
    if !doc.published_at.trim().is_empty() && matches!(plan.intent.as_str(), "news" | "factual") {
        quality += 0.10;
    }
    if !plan.topic.is_empty() && idx.doc_topic(cand.pos) == plan.topic {
        quality += 0.06;
    }
    let marketing_title = [
        "دانلود ", "خرید ", "قیمت ", "فروشگاه ", "لیست ", "آرشیو ", "سبد خرید",
        "download ", "buy ", "price ", "shop ",
    ]
    .iter()
    .any(|p| low_title.starts_with(p));
    if marketing_title && plan.intent != "download" {
        quality -= if plan.intent == "definition" || plan.intent == "howto" {
            0.28
        } else {
            0.12
        };
        if plan.intent == "definition" {
            intent_fit = (intent_fit - 0.2).max(0.0);
        }
    }
    // A definition answer that merely mentions the term in a list without a
    // definitional sentence is weak evidence.
    if plan.intent == "definition" && !def_cue {
        quality -= 0.15;
    }
    if plan.intent == "howto" && !how_cue {
        quality -= 0.12;
    }

    let retrieval = cand.retrieval.min(1.0);
    let mut relevance = 0.42 * coverage
        + 0.18 * retrieval
        + 0.13 * title_cov
        + 0.15 * intent_fit.clamp(0.0, 1.0)
        + 0.12 * quality.clamp(-0.6, 1.0);
    if home && plan.intent != "navigational" {
        relevance *= 0.82;
    }
    if plan.intent == "definition" && !def_cue {
        relevance *= 0.74;
    }
    if plan.intent == "howto" && !how_cue {
        relevance *= 0.8;
    }
    if plan.navigational {
        // Brand/navigation queries: the domain label is the strongest signal.
        intent_fit = (host_cov * 0.7 + title_cov * 0.3).min(1.0);
        relevance += 0.30 * host_cov + 0.12 * title_cov;
        if home {
            relevance += 0.16;
        }
        if host_cov == 0.0 && title_cov == 0.0 {
            relevance *= 0.45;
        }
    }
    // A definition/list answer whose title (or domain) doesn't name the
    // subject is only an incidental mention in someone else's article.
    if matches!(plan.intent.as_str(), "definition" | "list" | "howto")
        && n > 0.0
        && title_cov == 0.0
        && host_cov == 0.0
    {
        relevance *= if plan.intent == "howto" { 0.5 } else { 0.45 };
    }
    if plan.intent == "news" && !is_news_doc(doc) {
        relevance *= 0.78;
    }
    let relevance = relevance.clamp(0.0, 1.0);
    Some(Passage {
        pos: cand.pos,
        relevance,
        coverage,
        title_cov,
        host_cov,
        home,
        host_depth,
        retrieval,
    })
}

fn select_passages(
    idx: &Index,
    candidates: &HashMap<usize, Candidate>,
    plan: &SearchPlan,
    max_sources: usize,
) -> (Vec<Passage>, usize) {
    let host_first = plan.navigational
        || (plan.intent == "download"
            && plan.key_terms.iter().filter(|t| !is_intent_term(t)).count() == 1);
    let mut scored: Vec<Passage> = candidates
        .values()
        .filter_map(|c| score_candidate(idx, c, plan))
        .collect();
    scored.sort_by(|a, b| {
        b.relevance
            .partial_cmp(&a.relevance)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.retrieval.partial_cmp(&a.retrieval).unwrap_or(std::cmp::Ordering::Equal))
    });
    if host_first {
        // For brand/navigation queries the matching domain wins outright,
        // and its homepage beats deep listings.
        scored.sort_by(|a, b| {
            b.host_cov
                .partial_cmp(&a.host_cov)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.home.cmp(&a.home))
                .then_with(|| a.host_depth.cmp(&b.host_depth))
                .then_with(|| b.relevance.partial_cmp(&a.relevance).unwrap_or(std::cmp::Ordering::Equal))
        });
    }
    // When a strong match exists, don't dilute the evidence set with weak
    // incidental mentions (homepage news feeds, unrelated long pages).
    let top_rel = scored.first().map(|p| p.relevance).unwrap_or(0.0);
    let relative_floor = if top_rel >= 0.55 {
        (top_rel * 0.52).max(0.30)
    } else {
        0.0
    };
    let mut selected: Vec<Passage> = Vec::new();
    let mut per_domain: HashMap<String, usize> = HashMap::new();
    for threshold in [0.30_f64, 0.18_f64] {
        for p in &scored {
            if selected.len() >= max_sources {
                break;
            }
            if p.relevance < threshold
                || p.relevance < relative_floor
                || selected.iter().any(|x| x.pos == p.pos)
            {
                continue;
            }
            if p.coverage == 0.0 && p.retrieval < 0.82 {
                continue;
            }
            let dom = idx.docs()[p.pos]
                .domain
                .trim_start_matches("www.")
                .to_lowercase();
            let count = per_domain.entry(dom).or_insert(0);
            if *count >= 2 {
                continue;
            }
            *count += 1;
            selected.push(p.clone());
        }
        if selected.len() >= max_sources {
            break;
        }
    }
    selected.sort_by(|a, b| {
        let host_tie = if host_first {
            b.host_cov
                .partial_cmp(&a.host_cov)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.home.cmp(&a.home))
                .then_with(|| a.host_depth.cmp(&b.host_depth))
        } else {
            std::cmp::Ordering::Equal
        };
        host_tie
            .then_with(|| b.relevance.partial_cmp(&a.relevance).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| b.retrieval.partial_cmp(&a.retrieval).unwrap_or(std::cmp::Ordering::Equal))
    });
    (selected, scored.len())
}

fn is_sufficient(plan: &SearchPlan, selected: &[Passage]) -> bool {
    let Some(top) = selected.first() else {
        return false;
    };
    if plan.key_terms.is_empty() {
        return top.relevance >= 0.45;
    }
    // Definition/list questions need an answer about the subject itself, not
    // an incidental paragraph inside an article on another topic.
    if matches!(plan.intent.as_str(), "definition" | "list") && top.title_cov < 0.5 {
        return false;
    }
    if plan.navigational && top.title_cov < 0.5 && top.host_cov < 0.5 {
        return false;
    }
    let strong = top.relevance >= 0.55 && top.coverage >= 0.5;
    let supported = selected.len() >= 2
        && top.relevance >= 0.47
        && top.coverage >= 0.4
        && selected[1].relevance >= 0.32;
    strong || supported
}

fn confidence_from(plan: &SearchPlan, selected: &[Passage], sufficient: bool) -> f64 {
    let top = selected.first().map(|p| p.relevance).unwrap_or(0.0);
    let coverage_bonus = selected
        .first()
        .map(|p| p.coverage * 0.12)
        .unwrap_or(0.0);
    let diversity = selected.len().min(4) as f64 / 4.0;
    let mut c = top * 0.72 + coverage_bonus + diversity * 0.08 + if sufficient { 0.06 } else { 0.0 };
    if plan.key_terms.is_empty() {
        c = c.min(0.6);
    }
    c.clamp(0.0, 0.99)
}

/// Run the full search-agent retrieval pipeline against an in-memory index.
pub fn retrieve(
    idx: &Index,
    raw_query: &str,
    max_sources: usize,
    history: &[(String, String)],
    progress: Option<&(dyn Fn(&str, &str) + Send + Sync)>,
) -> AgentRetrieval {
    retrieve_with_safe(idx, raw_query, max_sources, history, progress, false)
}

/// Full retrieval pipeline with Safe Search filtering: when `safe_search` is
/// true, every planned sub-query excludes documents tagged `unsafe`.
pub fn retrieve_with_safe(
    idx: &Index,
    raw_query: &str,
    max_sources: usize,
    history: &[(String, String)],
    progress: Option<&(dyn Fn(&str, &str) + Send + Sync)>,
    safe_search: bool,
) -> AgentRetrieval {
    let max_sources = max_sources.clamp(1, 12);
    let cap = (max_sources * 7).max(28).min(88);
    let (effective, follow_up) = contextualize_query(raw_query, history);
    if let Some(cb) = progress {
        cb(
            "understanding",
            if follow_up {
                "در حال تحلیل پرسش پیگیرانه و اتصال آن به گفتگو…"
            } else {
                "در حال تحلیل پرسش، زبان و هدف جستجو…"
            },
        );
    }
    let intel = idx.analyze_query(&effective);
    let language = if intel.lang == "und" || intel.lang.is_empty() {
        "fa".to_string()
    } else {
        intel.lang.clone()
    };
    let intent = classify_intent(&effective, &intel);
    let terms = key_terms(&effective);
    let word_count = effective.split_whitespace().count();
    let navigational = terms.len() == 1
        && word_count <= 2
        && !effective.contains('?')
        && !effective.contains('؟')
        && !matches!(
            intent.as_str(),
            "definition" | "howto" | "comparison" | "news" | "list" | "download"
        );
    let queries = split_queries_for_plan(&effective, &intent, &intel, &terms);
    let mut plan = SearchPlan {
        original: raw_query.trim().to_string(),
        effective_query: effective,
        language,
        intent,
        topic: intel.topic.clone(),
        key_terms: terms,
        queries,
        follow_up,
        navigational,
    };
    if let Some(cb) = progress {
        cb(
            "planning",
            &format!(
                "برنامهٔ جستجو: هدف «{}» با {} زیرپرسش…",
                plan.intent,
                plan.queries.len()
            ),
        );
    }

    let mut candidates: HashMap<usize, Candidate> = HashMap::new();
    run_queries(idx, &plan.queries, &mut candidates, cap, progress, safe_search);
    if let Some(cb) = progress {
        cb(
            "reranking",
            &format!("رتبه‌بندی {} نامزد و بررسی پوشش پرسش…", candidates.len()),
        );
    }
    let (mut selected, mut scored_count) = select_passages(idx, &candidates, &plan, max_sources);
    let mut sufficient = is_sufficient(&plan, &selected);
    let mut rounds = 1usize;

    if (!sufficient || selected.len() < 2.min(max_sources)) && rounds < 2 {
        let extra = refinement_queries(idx, &plan);
        if !extra.is_empty() {
            if let Some(cb) = progress {
                cb(
                    "refining",
                    &format!("نتایج کافی نبود؛ {} جستجوی تکمیلی…", extra.len()),
                );
            }
            plan.queries.extend(extra.clone());
            run_queries(idx, &extra, &mut candidates, cap, progress, safe_search);
            let (sel2, count2) = select_passages(idx, &candidates, &plan, max_sources);
            selected = sel2;
            scored_count = count2;
            sufficient = is_sufficient(&plan, &selected);
            rounds = 2;
        }
    }

    let confidence = confidence_from(&plan, &selected, sufficient);
    if let Some(cb) = progress {
        cb(
            "verified",
            &format!(
                "{} منبع از {} نامزد انتخاب شد (اطمینان {:.0}%).",
                selected.len(),
                scored_count,
                confidence * 100.0
            ),
        );
    }
    AgentRetrieval {
        plan,
        passages: selected,
        sufficient,
        confidence,
        rounds,
        candidates: scored_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Doc;
    use crate::lexicon::Lexicon;

    fn doc(
        id: usize,
        domain: &str,
        url: &str,
        title: &str,
        body: &str,
        published: &str,
    ) -> Doc {
        Doc {
            id,
            url: url.into(),
            domain: domain.into(),
            title: title.into(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.into(),
            lang: "fa".into(),
            published_at: published.into(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        }
    }

    fn index() -> Index {
        let docs = vec![
            doc(
                0,
                "fa.wikipedia.org",
                "https://fa.wikipedia.org/wiki/%D9%85%D8%A7%DB%8C%D9%86%DA%A9%D8%B1%D9%81%D8%AA",
                "ماینکرفت - ویکی‌پدیا، دانشنامهٔ آزاد",
                "ماینکرفت یک بازی ویدیویی سندباکس است که توسط موژانگ ساخته شده است. بازیکنان در دنیای بلوکی می‌توانند بسازند و کاوش کنند. این بازی در سال ۲۰۱۱ منتشر شد و یکی از پرفروش‌ترین بازی‌های تاریخ است. ماینکرفت در آموزش، خلاقیت و برنامه‌نویسی هم استفاده می‌شود.",
                "",
            ),
            doc(
                1,
                "mag.cafebazaar.ir",
                "https://mag.cafebazaar.ir/lists/games",
                "مجله بازار؛ دنیای بازی و برنامه‌های اندرویدی",
                "در این فهرست بهترین بازی‌های اندرویدی مثل ماینکرفت و خرید برنامه‌های پولی را ببینید. دانلود بازی ماینکرفت برای گوشی و قیمت اشتراک ویژه. ".repeat(4).as_str(),
                "",
            ),
            doc(
                2,
                "digiato.com",
                "https://digiato.com/artificial-intelligence/ai-progress-top-models-2026-review",
                "کارنامه هوش مصنوعی در سال ۲۰۲۶: گذار از چت‌بات‌های ساده",
                "هوش مصنوعی شاخه‌ای از علوم رایانه است که ماشین‌ها را به یادگیری و تصمیم‌گیری توانمند می‌کند. مدل‌های زبانی بزرگ نمونه‌ای از پیشرفت هوش مصنوعی هستند و در سال ۲۰۲۶ تحول تازه‌ای ایجاد کردند.",
                "2026-11-01",
            ),
            doc(
                3,
                "fa.wikipedia.org",
                "https://fa.wikipedia.org/wiki/%D9%87%D9%88%D8%B4_%D9%85%D8%B5%D9%86%D9%88%D8%B9%DB%8C",
                "هوش مصنوعی - ویکی‌پدیا، دانشنامهٔ آزاد",
                "هوش مصنوعی (به انگلیسی: Artificial Intelligence) شاخه‌ای از علوم رایانه است که به ساخت سامانه‌های هوشمند می‌پردازد. این حوزه شامل یادگیری ماشین، بینایی ماشین و پردازش زبان طبیعی است. هدف هوش مصنوعی تقلید از توانایی‌های انسان مانند استدلال و یادگیری است.",
                "",
            ),
            doc(
                4,
                "a.example",
                "https://a.example/topic/ai",
                "هوش مصنوعی - موضوع",
                "صفحهٔ موضوع هوش مصنوعی شامل فهرست مطالب و دسته‌بندی مقالات است. ".repeat(6).as_str(),
                "",
            ),
            doc(
                5,
                "spam.example",
                "https://spam.example/",
                "مجله بازی و برنامه‌ها",
                "بهترین بازی‌ها هوش مصنوعی و ماینکرفت در این خانه صفحه اصلی سایت است. ".repeat(8).as_str(),
                "",
            ),
        ];
        Index::from_docs_with_lexicon(docs, Lexicon::seed())
    }

    #[test]
    fn plan_classifies_intents_and_extracts_key_terms() {
        let idx = index();
        let def = retrieve(&idx, "ماینکرفت چیست؟", 4, &[], None);
        assert_eq!(def.plan.intent, "definition");
        assert_eq!(def.plan.key_terms, vec!["ماینکرفت"]);
        assert!(def.plan.queries.iter().any(|q| q.role == "core" && q.query == "ماینکرفت"));
        let how = retrieve(&idx, "چطور پایتون یاد بگیرم؟", 4, &[], None);
        assert_eq!(how.plan.intent, "howto");
        assert!(how.plan.key_terms.contains(&"پایتون".to_string()));
        assert!(!how.plan.key_terms.contains(&"یاد".to_string()));
        assert!(how.plan.queries.iter().any(|q| q.query.contains("آموزش")));
        let news = retrieve(&idx, "آخرین اخبار هوش مصنوعی", 4, &[], None);
        assert_eq!(news.plan.intent, "news");
    }

    #[test]
    fn comparison_plan_splits_entities() {
        let idx = index();
        let cmp = retrieve(&idx, "پایتون یا جاوااسکریپت کدام بهتر است", 4, &[], None);
        assert_eq!(cmp.plan.intent, "comparison");
        assert!(cmp.plan.key_terms.iter().any(|t| t == "پایتون"));
        assert!(cmp.plan.key_terms.iter().any(|t| t == "جاوااسکریپت"));
        assert!(cmp.plan.queries.iter().any(|q| q.role == "comparison"));
    }

    #[test]
    fn retrieval_prefers_definition_article_over_listing_and_rejects_topic_pages() {
        let idx = index();
        let res = retrieve(&idx, "ماینکرفت چیست؟", 4, &[], None);
        assert!(!res.passages.is_empty(), "{res:?}");
        let top = &idx.docs()[res.passages[0].pos];
        assert!(top.domain.contains("wikipedia.org"), "top={}", top.title);
        assert!(res.sufficient, "confidence={} pass={:?}", res.confidence, res.passages);
        // Topic/listing/homepage pages must never be selected.
        let ai = retrieve(&idx, "هوش مصنوعی چیست؟", 4, &[], None);
        assert!(!ai.passages.is_empty());
        assert!(ai.passages.iter().all(|p| !idx.docs()[p.pos].url.contains("/topic/")));
        assert!(ai.passages.iter().all(|p| !idx.docs()[p.pos].url.ends_with(".example/")));
        assert!(ai.passages[0].coverage >= 0.5);
    }

    #[test]
    fn definition_rejects_incidental_body_mentions() {
        let docs = vec![
            doc(
                0,
                "fa.wikipedia.org",
                "https://fa.wikipedia.org/wiki/%D8%A7%DB%8C%DA%A9%D8%B3%E2%80%8C%D8%A8%D8%A7%DA%A9%D8%B3",
                "ایکس‌باکس گیم استودیوز - ویکی‌پدیا، دانشنامهٔ آزاد",
                "ایکس‌باکس گیم استودیوز یک ناشر بازی ویدیویی آمریکایی است که در سال ۲۰۰۷ تأسیس شد. این شرکت بازی ماینکرفت را در سال ۲۰۱۴ خرید و زیرمجموعه‌های آن در سال ۲۰۱۸ گسترش یافتند. ماینکرفت یکی از بازی‌های محبوب این استودیو است.",
                "2020-01-01",
            ),
            doc(
                1,
                "fa.wikipedia.org",
                "https://fa.wikipedia.org/wiki/%D9%85%D8%A7%DB%8C%D9%86%DA%A9%D8%B1%D9%81%D8%AA",
                "ماینکرفت - ویکی‌پدیا، دانشنامهٔ آزاد",
                "ماینکرفت یک بازی ویدیویی سندباکس است که توسط موژانگ ساخته شد. بازیکنان در دنیای بلوکی کاوش و ساخت‌وساز می‌کنند. این بازی یکی از پرفروش‌ترین بازی‌های تاریخ است و در سال ۲۰۱۱ به‌طور رسمی منتشر شد. نسخه‌های متعددی از آن برای رایانه، کنسول و گوشی همراه عرضه شده‌اند.",
                "",
            ),
        ];
        let idx = Index::from_docs_with_lexicon(docs, Lexicon::seed());
        let res = retrieve(&idx, "ماینکرفت چیست؟", 4, &[], None);
        assert!(!res.passages.is_empty());
        assert!(
            idx.docs()[res.passages[0].pos].title.contains("ماینکرفت"),
            "top={}",
            idx.docs()[res.passages[0].pos].title
        );
        assert!(res.sufficient);
        // Drop the real definition: the incidental mention must not be
        // presented as a sufficient definition.
        let only_mention = vec![idx.docs()[0].clone()];
        let idx2 = Index::from_docs_with_lexicon(only_mention, Lexicon::seed());
        let weak = retrieve(&idx2, "ماینکرفت چیست؟", 4, &[], None);
        assert!(!weak.sufficient || weak.passages.is_empty(), "{weak:?}");
    }

    #[test]
    fn howto_penalizes_articles_not_about_the_subject() {
        let docs = vec![
            doc(
                0,
                "fa.wikipedia.org",
                "https://fa.wikipedia.org/wiki/%D9%BE%D8%A7%DB%8C%D8%AA%D9%88%D9%86",
                "پایتون (زبان برنامه‌نویسی) - ویکی‌پدیا، دانشنامهٔ آزاد",
                "پایتون یک زبان برنامه‌نویسی چندپارادایمی است که برای آموزش برنامه‌نویسی و توسعهٔ وب کاربرد دارد. این زبان توسط گویدو ون روسوم طراحی شد و کتابخانه‌های فراوانی برای یادگیری آن وجود دارد. بسیاری از دوره‌های آموزش پایتون در دانشگاه‌ها تدریس می‌شوند.",
                "",
            ),
            doc(
                1,
                "digiato.com",
                "https://digiato.com/artificial-intelligence/anthropic-new-language",
                "آنتروپیک زبان برنامه‌نویسی جدید منتشر کرد",
                "آنتروپیک یک زبان برنامه‌نویسی جدید برای عامل‌های هوش مصنوعی معرفی کرد. همچنین یک شبیه‌ساز رسمی از پردازنده‌ها ساخته شده که می‌تواند برنامه‌هایی مثل پایتون و جاوا را اجرا کند. این شرکت می‌گوید ابزارهای تازه‌اش امنیت بیشتری دارند و توسعه‌دهندگان می‌توانند از آن‌ها استفاده کنند.",
                "",
            ),
        ];
        let idx = Index::from_docs_with_lexicon(docs, Lexicon::seed());
        let res = retrieve(&idx, "آموزش پایتون", 3, &[], None);
        assert!(!res.passages.is_empty());
        assert!(
            idx.docs()[res.passages[0].pos].title.contains("پایتون"),
            "top={}",
            idx.docs()[res.passages[0].pos].title
        );
        assert!(
            res.passages.iter().all(|p| idx.docs()[p.pos].domain == "fa.wikipedia.org"),
            "weak off-subject article selected: {:?}",
            res.passages.iter().map(|p| &idx.docs()[p.pos].title).collect::<Vec<_>>()
        );
    }

    #[test]
    fn download_brand_query_prefers_matching_domain_homepage() {
        let docs = vec![
            doc(
                0,
                "cafebazaar.ir",
                "https://cafebazaar.ir/",
                "دانلود برنامه و بازی برای اندروید | بازار",
                "بازار، بزرگ‌ترین استور فارسی‌زبان کامل‌ترین مرجع بازی‌ها و برنامه‌های اندروید در ایران است. دانلود و نصب هزاران برنامهٔ رایگان و غیررایگان اندروید در بازار انجام می‌شود و کاربران می‌توانند برنامه‌های محبوب خود را به‌روزرسانی کنند و از امکانات امنیتی بهره ببرند.",
                "",
            ),
            doc(
                1,
                "digiato.com",
                "https://digiato.com/apps/divar-download",
                "دانلود برنامه دیوار جدید (Divar)؛ بزرگ‌ترین پلتفرم آگهی ایران",
                "برای دانلود بازی‌های ایرانی اندروید می‌توانید فروشگاه‌هایی مانند کافه‌بازار و مایکت را بررسی کنید. این برنامه‌ها روی اندروید نصب می‌شوند و کاربران زیادی دارند و هر روز به‌روزرسانی می‌شوند تا تجربهٔ بهتری برای بازی‌های موبایل فراهم کنند.",
                "",
            ),
        ];
        let idx = Index::from_docs_with_lexicon(docs, Lexicon::seed());
        let res = retrieve(&idx, "دانلود بازار", 3, &[], None);
        assert_eq!(res.plan.intent, "download");
        assert!(res.plan.queries.iter().any(|q| q.query == "بازار"));
        assert!(!res.passages.is_empty());
        assert_eq!(idx.docs()[res.passages[0].pos].domain, "cafebazaar.ir");
    }

    #[test]
    fn navigational_short_query_prefers_matching_domain_homepage() {
        let docs = vec![
            doc(
                0,
                "cafebazaar.ir",
                "https://cafebazaar.ir/",
                "دانلود برنامه و بازی برای اندروید | بازار",
                "بازار، بزرگ‌ترین استور فارسی‌زبان و کامل‌ترین مرجع بازی‌ها و برنامه‌های اندروید در ایران است. بازار امن با آنتی‌ویروس برنامه‌ها را بررسی می‌کند و هزاران برنامهٔ رایگان و غیررایگان دارد.",
                "",
            ),
            doc(
                1,
                "fa.wikipedia.org",
                "https://fa.wikipedia.org/wiki/%D9%86%D8%AA%E2%80%8C%D8%A8%D8%A7%D8%B2%D8%A7%D8%B1_Chrome",
                "نت‌بازار Chrome - ویکی‌پدیا، دانشنامهٔ آزاد",
                "نت‌بازار Chrome یا کروم وب استور یک فروشگاه اینترنتی برنامه‌های کاربردی وب گوگل است که مخصوص مرورگر گوگل کروم عرضه شده است. این فروشگاه برنامه‌های افزودنی و پوسته‌های مختلفی دارد.",
                "",
            ),
        ];
        let idx = Index::from_docs_with_lexicon(docs, Lexicon::seed());
        let res = retrieve(&idx, "بازار", 3, &[], None);
        assert!(res.plan.navigational);
        assert!(!res.passages.is_empty());
        assert_eq!(idx.docs()[res.passages[0].pos].domain, "cafebazaar.ir");
        assert!(res.sufficient, "{res:?}");
    }

    #[test]
    fn retrieval_domain_diversity_and_weak_query_gate() {
        let idx = index();
        let res = retrieve(&idx, "هوش مصنوعی", 6, &[], None);
        assert!(res.passages.len() <= 6);
        let mut per: HashMap<String, usize> = HashMap::new();
        for p in &res.passages {
            *per.entry(idx.docs()[p.pos].domain.clone()).or_insert(0) += 1;
        }
        assert!(per.values().all(|c| *c <= 2));
        let weak = retrieve(&idx, "zxqvw plmokn", 4, &[], None);
        assert!(weak.passages.is_empty() || !weak.sufficient, "{weak:?}");
    }

    #[test]
    fn follow_up_merges_previous_user_question() {
        let history = vec![
            ("user".to_string(), "ماینکرفت چیست؟".to_string()),
            ("assistant".to_string(), "پاسخ قبلی".to_string()),
        ];
        let (q, follow) = contextualize_query("بیشتر توضیح بده", &history);
        assert!(follow && q.contains("ماینکرفت") && q.contains("بیشتر"));
        let (q2, follow2) = contextualize_query("پایتون چیست؟", &history);
        assert!(!follow2 && q2 == "پایتون چیست؟");
    }

    #[test]
    fn retrieval_runs_refinement_when_first_round_is_weak() {
        let idx = index();
        let res = retrieve(&idx, "هوش مصنوعی تعریف", 4, &[], None);
        assert!(res.rounds >= 1);
        assert!(res.plan.queries.iter().any(|q| q.role == "original"));
        // Progress callback receives pipeline stages.
        let stages = std::sync::Mutex::new(Vec::<String>::new());
        let cb = |step: &str, _text: &str| stages.lock().unwrap().push(step.to_string());
        let _ = retrieve(&idx, "ماینکرفت چیست؟", 3, &[], Some(&cb));
        let seen = stages.lock().unwrap();
        assert!(seen.iter().any(|s| s == "understanding"));
        assert!(seen.iter().any(|s| s == "planning"));
        assert!(seen.iter().any(|s| s == "searching"));
        assert!(seen.iter().any(|s| s == "reranking"));
        assert!(seen.iter().any(|s| s == "verified"));
    }
}
