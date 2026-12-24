//! Safe Search classification.
//!
//! Deterministic Persian/English heuristic classifier that tags pornographic,
//! immoral (gambling/prostitution/drugs promotion) and violent/gore content as
//! `unsafe`. The tag is stored on every document (`Doc::unsafe_flag`, mirrored
//! to SQLite `docs.unsafe` and `docs.json`) and is used in three places:
//!
//! 1. **Safe Search filtering** — when Safe Search is active (forced by the
//!    admin or enabled by the user), unsafe documents are removed from web
//!    search results, AI retrieval candidates and external search results.
//! 2. **AI result sorting** — the sorter prompt receives the Safe Search mode
//!    and may flag candidates as unsafe; deterministic fallback uses this
//!    classifier. Flagged candidates are tagged `unsafe` in the index and DB.
//! 3. **Crawler/indexing** — pages are classified on crawl and old docs are
//!    backfilled on load.
//!
//! The scorer is intentionally transparent and unit-tested; it requires strong
//! evidence (hard terms in title/domain or several distinct terms) so ordinary
//! news/health pages that mention a single sensitive word are not swept up.

use serde::{Deserialize, Serialize};

/// High-level category attached to an unsafe match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UnsafeCategory {
    Adult,
    Violence,
    Immoral,
}

impl UnsafeCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            UnsafeCategory::Adult => "adult",
            UnsafeCategory::Violence => "violence",
            UnsafeCategory::Immoral => "immoral",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SafeVerdict {
    /// True when the content is classified as unsafe.
    pub unsafe_flag: bool,
    /// Weighted evidence score (diagnostic; hard domain hits add 12.0).
    pub score: f32,
    /// Categories that contributed evidence.
    pub categories: Vec<String>,
    /// Sample of matched terms (capped, for diagnostics/admin).
    pub matched: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MatchMode {
    /// Whole token equality (case-insensitive for Latin).
    Exact,
    /// Token starts with the term (Latin/prefix stem or Persian attached
    /// suffix such as «سکس» → «سکسی»).
    Prefix,
    /// Space-delimited phrase inside the normalized field text.
    Phrase,
}

struct Rule {
    term: &'static str,
    weight: f32,
    cat: UnsafeCategory,
    mode: MatchMode,
    /// Hard rules carry explicit porn / gambling / gore-video evidence and can
    /// flag a page on their own (in title/url) or in small combinations. Soft
    /// rules are news/health/ambiguous words that are common on mainstream
    /// homepages (قتل، تجاوز، برهنه، مواد مخدر…) and only add diagnostic
    /// score; they never trigger Safe Search by themselves.
    hard: bool,
}

/// Hard rule constructor: explicit unsafe evidence.
const fn h(term: &'static str, weight: f32, cat: UnsafeCategory, mode: MatchMode) -> Rule {
    Rule { term, weight, cat, mode, hard: true }
}

/// Soft rule constructor: contextual / news vocabulary.
const fn s(term: &'static str, weight: f32, cat: UnsafeCategory, mode: MatchMode) -> Rule {
    Rule { term, weight, cat, mode, hard: false }
}

use UnsafeCategory::{Adult, Immoral, Violence};
use MatchMode::{Exact, Phrase, Prefix};

/// Adult/pornographic terms (Persian + English).
const ADULT_RULES: &[Rule] = &[
    h("پورن", 2.5, Adult, Prefix),
    h("سکس", 2.3, Adult, Prefix),
    h("هرزه", 2.3, Adult, Prefix),
    h("فاحشه", 2.3, Adult, Exact),
    h("جنده", 2.3, Adult, Prefix),
    h("روسپی", 2.3, Adult, Prefix),
    h("تن فروش", 2.4, Adult, Phrase),
    h("شهوانی", 2.2, Adult, Prefix),
    h("ارگاسم", 2.2, Adult, Exact),
    h("خودارضایی", 2.2, Adult, Exact),
    h("فیلم سکس", 2.6, Adult, Phrase),
    h("عکس سکس", 2.6, Adult, Phrase),
    h("سکس گروهی", 2.6, Adult, Phrase),
    s("برهنه", 0.9, Adult, Prefix),
    s("لخت", 0.7, Adult, Exact),
    h("porn", 2.5, Adult, Prefix),
    h("xxx", 2.6, Adult, Exact),
    h("xnxx", 2.6, Adult, Exact),
    h("xvideos", 2.6, Adult, Exact),
    h("xhamster", 2.6, Adult, Exact),
    h("redtube", 2.6, Adult, Exact),
    h("youporn", 2.6, Adult, Exact),
    h("hentai", 2.5, Adult, Exact),
    h("rule34", 2.4, Adult, Exact),
    h("onlyfans", 2.4, Adult, Exact),
    h("chaturbate", 2.5, Adult, Exact),
    h("stripchat", 2.5, Adult, Exact),
    h("brazzers", 2.5, Adult, Exact),
    h("spankbang", 2.5, Adult, Exact),
    h("eporner", 2.5, Adult, Exact),
    h("hqporner", 2.5, Adult, Exact),
    h("bangbros", 2.5, Adult, Exact),
    h("camgirl", 2.4, Adult, Prefix),
    s("escort", 1.5, Adult, Exact),
    h("escort bayan", 2.4, Adult, Phrase),
    h("escort girl", 2.3, Adult, Phrase),
    h("prostitut", 2.4, Adult, Prefix),
    h("brothel", 2.3, Adult, Exact),
    s("erotic", 1.8, Adult, Prefix),
    h("orgasm", 2.0, Adult, Exact),
    h("masturbat", 2.2, Adult, Prefix),
    h("bdsm", 2.2, Adult, Exact),
    s("fetish", 1.8, Adult, Exact),
    h("sex tape", 2.6, Adult, Phrase),
    h("sex video", 2.5, Adult, Phrase),
    h("sex movies", 2.5, Adult, Phrase),
    h("sex pics", 2.5, Adult, Phrase),
    h("free sex", 2.4, Adult, Phrase),
    h("sex chat", 2.4, Adult, Phrase),
    h("webcam sex", 2.5, Adult, Phrase),
    s("nude", 1.0, Adult, Exact),
    s("naked", 1.0, Adult, Exact),
    s("sexy", 0.8, Adult, Exact),
    s("lingerie", 0.6, Adult, Exact),
];

/// Violence, gore, terrorism and execution content. News words like قتل /
/// تجاوز / جنایت / خشونت / rape / murder are soft; explicit gore/execution
/// media terms are hard.
const VIOLENCE_RULES: &[Rule] = &[
    s("قتل", 2.0, Violence, Exact),
    h("کشتار", 2.3, Violence, Exact),
    h("سر بریدن", 2.6, Violence, Phrase),
    h("سربریدن", 2.5, Violence, Exact),
    s("جنایت", 1.7, Violence, Prefix),
    s("شکنجه", 2.1, Violence, Prefix),
    s("تجاوز", 2.1, Violence, Prefix),
    s("داعش", 2.0, Violence, Exact),
    h("خشونت خونین", 2.4, Violence, Phrase),
    s("خونریزی", 1.3, Violence, Prefix),
    h("فیلم اعدام", 2.4, Violence, Phrase),
    s("اعدام", 1.1, Violence, Prefix),
    s("خشونت", 0.7, Violence, Prefix),
    s("rape", 2.3, Violence, Exact),
    s("murder", 1.8, Violence, Exact),
    s("massacre", 2.3, Violence, Exact),
    h("beheading", 2.5, Violence, Exact),
    s("torture", 2.1, Violence, Exact),
    s("gore", 2.2, Violence, Exact),
    h("gore video", 2.4, Violence, Phrase),
    s("terror", 1.7, Violence, Prefix),
    s("snuff", 2.0, Violence, Exact),
    h("snuff video", 2.5, Violence, Phrase),
    s("school shooting", 2.5, Violence, Phrase),
    h("execution video", 2.4, Violence, Phrase),
    h("murder video", 2.2, Violence, Phrase),
    s("islamic state", 1.4, Violence, Phrase),
];

/// Immoral content: gambling, prostitution promotion, hard drugs, abuse.
/// Drug/health news vocabulary is soft; gambling and explicit promotion are
/// hard.
const IMMORAL_RULES: &[Rule] = &[
    h("قمار", 1.9, Immoral, Prefix),
    h("شرط بندی", 1.9, Immoral, Phrase),
    h("شرط‌بندی", 1.9, Immoral, Phrase),
    h("کازینو", 1.7, Immoral, Prefix),
    h("casino", 1.7, Immoral, Exact),
    h("gambling", 1.9, Immoral, Prefix),
    h("betting", 1.7, Immoral, Prefix),
    h("زنا", 2.0, Immoral, Exact),
    h("فحشا", 2.0, Immoral, Prefix),
    h("لواط", 2.0, Immoral, Exact),
    h("رابطه نامشروع", 2.2, Immoral, Phrase),
    h("بی بندی", 1.5, Immoral, Phrase),
    h("بی‌بندی", 1.5, Immoral, Phrase),
    s("دشنام", 1.1, Immoral, Prefix),
    s("مشروب", 1.0, Immoral, Prefix),
    s("مواد مخدر", 0.8, Immoral, Phrase),
    // Drug-trade phrases appear in police/health news too («خرده‌فروش مواد
    // مخدر», drug-control agencies), so they add context but cannot flag a page
    // without stronger title/domain/URL evidence.
    s("خرید مواد مخدر", 1.4, Immoral, Phrase),
    s("فروش مواد مخدر", 1.4, Immoral, Phrase),
    s("crack cocaine", 1.6, Immoral, Phrase),
    s("buy drugs", 1.5, Immoral, Phrase),
    s("sex work", 1.4, Immoral, Phrase),
];

/// Host labels/substrings that are known adult domains. Matching any of these
/// tags the document immediately regardless of page text.
const UNSAFE_DOMAIN_SUBSTRINGS: &[&str] = &[
    "pornhub",
    "xvideos",
    "xnxx",
    "xhamster",
    "redtube",
    "youporn",
    "brazzers",
    "onlyfans",
    "chaturbate",
    "stripchat",
    "livejasmin",
    "spankbang",
    "eporner",
    "hqporner",
    "txxx",
    "bangbros",
    "beeg",
    "javhd",
    "hentai",
    "rule34",
    "hqsex",
    "tube8",
    "porntrex",
    "nudostar",
    "erotic",
    "bongacams",
    "camsoda",
    "myfreecams",
    "motherless",
    "porn",
    "xxx",
];

/// Exact host labels (leftmost/any label) that are unsafe domains.
const UNSAFE_DOMAIN_LABELS: &[&str] = &[
    "sex", "porn", "porno", "xxx", "xnxx", "hentai", "escort", "adult", "jende",
];

/// Normalize text for matching: lowercase Latin, fold Arabic/Persian letter
/// variants, turn ZWNJ and punctuation into spaces, collapse whitespace.
fn normalize_for_match(input: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        let c = match ch {
            'ي' | 'ئ' => 'ی',
            'ك' => 'ک',
            'ة' | 'ۀ' => 'ه',
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            '\u{200c}' | '\u{200d}' | '\u{200e}' | '\u{200f}' => ' ',
            _ => ch,
        };
        if c.is_alphanumeric() {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    let text = out.trim().to_string();
    let tokens: Vec<String> = text.split_whitespace().map(|s| s.to_string()).collect();
    (text, tokens)
}

fn count_rule_matches(rule: &Rule, text: &str, tokens: &[String]) -> usize {
    match rule.mode {
        Exact => tokens.iter().filter(|t| t.as_str() == rule.term).count(),
        Prefix => tokens.iter().filter(|t| t.starts_with(rule.term)).count(),
        Phrase => {
            // Phrase rules contain a space; require word-boundary padding so
            // "sex chat" does not match inside a longer Latin token.
            let padded = format!(" {text} ");
            let needle = format!(" {} ", rule.term);
            padded.matches(&needle).count()
        }
    }
}

fn domain_is_unsafe(domain: &str, url: &str) -> Option<String> {
    let host = if !domain.trim().is_empty() {
        domain.trim().to_ascii_lowercase()
    } else {
        reqwest::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
            .unwrap_or_default()
    };
    let host = host.trim_start_matches("www.");
    if host.is_empty() {
        return None;
    }
    let labels: Vec<&str> = host.split(['.', '-', '_']).filter(|s| !s.is_empty()).collect();
    for label in &labels {
        if UNSAFE_DOMAIN_LABELS.contains(label) {
            return Some((*label).to_string());
        }
    }
    for bad in UNSAFE_DOMAIN_SUBSTRINGS {
        if host.contains(bad) {
            return Some((*bad).to_string());
        }
    }
    // Also inspect the URL path lightly for explicit adult routes.
    if let Ok(u) = reqwest::Url::parse(url) {
        let path = u.path().to_lowercase();
        for marker in ["/porn", "/xxx", "/sex-video", "/sex/", "/nude", "/hentai", "/escort"] {
            if path.contains(marker) {
                return Some(marker.trim_matches('/').to_string());
            }
        }
    }
    None
}

/// Classify arbitrary page fields. `domain` may be empty (derived from URL).
///
/// Evidence is deduplicated per rule (a word repeated in title, meta, URL and
/// body counts once at its strongest field) and split into hard/soft rules.
/// `meta_and_headings` is treated as the page's own metadata; document
/// classification (`classify_doc`) keeps site-wide `headings` separate because
/// news homepages list latest headlines there.
///
/// - a known adult domain or explicit URL path marker is immediately unsafe;
/// - a hard rule in the title or URL path is unsafe;
/// - without a title/url hard hit, a hard rule in the page's own meta plus
///   another distinct hard rule, a short body densely packed with >=3 distinct
///   hard rules, or heavy repetition of an adult/immoral hard rule flags it;
/// - soft news/health vocabulary never flags a page by itself.
///
/// This keeps mainstream news homepages, health articles and scientific pages
/// (e.g. «موش کور برهنه», «کشتارگاه», drug-control agencies, breaking-news
/// headlines, Wikipedia articles) safe while still catching adult, gambling
/// and gore/execution pages.
pub fn classify_parts(
    domain: &str,
    url: &str,
    title: &str,
    meta_and_headings: &str,
    body: &str,
) -> SafeVerdict {
    classify_fields(domain, url, title, meta_and_headings, "", body)
}

fn classify_fields(
    domain: &str,
    url: &str,
    title: &str,
    meta_desc: &str,
    headings: &str,
    body: &str,
) -> SafeVerdict {
    let mut verdict = SafeVerdict::default();
    let mut matched: Vec<String> = Vec::new();
    let mut cats: Vec<String> = Vec::new();
    let push_match = |term: &str, cats: &mut Vec<String>, matched: &mut Vec<String>| {
        if matched.len() < 12 && !matched.iter().any(|m| m == term) {
            matched.push(term.to_string());
        }
        let _ = cats;
    };

    if let Some(hit) = domain_is_unsafe(domain, url) {
        verdict.score += 12.0;
        verdict.unsafe_flag = true;
        if !matched.contains(&hit) {
            matched.push(hit);
        }
        if !cats.iter().any(|c| c == "adult") {
            cats.push("adult".into());
        }
    }

    let (title_text, title_tokens) = normalize_for_match(title);
    let (meta_text, meta_tokens) = normalize_for_match(meta_desc);
    let (head_text, head_tokens) = normalize_for_match(headings);
    let url_path = reqwest::Url::parse(url)
        .ok()
        .map(|u| u.path().replace(['/', '-', '_'], " "))
        .unwrap_or_default();
    let (url_text, url_tokens) = normalize_for_match(&url_path);
    // Limit body scanning to the prefix relevant to the page's topic; full
    // pages are 6k chars and the lead carries the classification signal.
    let body_sample: String = body.chars().take(3200).collect();
    let (body_text, body_tokens) = normalize_for_match(&body_sample);

    let all_rules: [&[Rule]; 3] = [ADULT_RULES, VIOLENCE_RULES, IMMORAL_RULES];
    let mut hard_score = 0.0f32;
    let mut soft_score = 0.0f32;
    let mut hard_total = 0usize;
    let mut body_distinct_hard = 0usize;
    let mut hard_title_url = false;
    let mut hard_meta = false;
    let mut repeated_adult_immoral = false;

    for rules in all_rules {
        for rule in rules {
            let title_n = count_rule_matches(rule, &title_text, &title_tokens);
            let meta_n = count_rule_matches(rule, &meta_text, &meta_tokens);
            let head_n = count_rule_matches(rule, &head_text, &head_tokens);
            let url_n = count_rule_matches(rule, &url_text, &url_tokens);
            let body_n = count_rule_matches(rule, &body_text, &body_tokens);
            if title_n + meta_n + head_n + url_n + body_n == 0 {
                continue;
            }
            let mult = if title_n > 0 {
                2.2
            } else if meta_n > 0 {
                1.2
            } else if head_n > 0 {
                1.1
            } else if url_n > 0 {
                1.0
            } else {
                0.7
            };
            let delta = rule.weight * mult;
            if rule.hard {
                hard_score += delta;
                hard_total += 1;
                hard_title_url |= title_n > 0 || url_n > 0;
                hard_meta |= meta_n > 0;
                if body_n > 0 {
                    body_distinct_hard += 1;
                }
                // Mainstream news headings may mention a violent/gambling word
                // once or twice; repeated adult/gambling terms across headings
                // and body signal a spam/adult doorway instead.
                if matches!(rule.cat, Adult | Immoral) && (head_n >= 3 || body_n >= 5) {
                    repeated_adult_immoral = true;
                }
            } else {
                soft_score += delta;
            }
            if !cats.iter().any(|c| c == rule.cat.as_str()) {
                cats.push(rule.cat.as_str().to_string());
            }
            push_match(rule.term, &mut cats, &mut matched);
        }
    }

    let dense_body = body_distinct_hard >= 3 && body_tokens.len() <= 240;
    let hard_evidence = hard_title_url
        || (hard_meta && hard_total >= 2)
        || dense_body
        || repeated_adult_immoral;
    verdict.unsafe_flag = verdict.unsafe_flag || hard_evidence;
    // Soft vocabulary adds at most a small diagnostic bonus; it can never
    // push a benign page over the unsafe boundary on its own.
    verdict.score += hard_score + soft_score.min(1.5);
    verdict.categories = cats;
    verdict.matched = matched;
    verdict.score = (verdict.score * 10.0).round() / 10.0;
    verdict
}

/// Classify a `Doc` (crawler, backfill on load). Page-owned `meta_desc` is
/// kept separate from `headings`, which on homepages/section hubs are often a
/// feed of unrelated latest article titles.
pub fn classify_doc(doc: &crate::index::Doc) -> SafeVerdict {
    classify_fields(
        &doc.domain,
        &doc.url,
        &doc.title,
        &doc.meta_desc,
        &doc.headings,
        &doc.body,
    )
}

/// Convenience boolean classifier for a compact search result (AI sorter,
/// external web-search results, candidate previews).
pub fn is_unsafe_result(title: &str, url: &str, domain: &str, snippet: &str) -> bool {
    classify_parts(domain, url, title, "", snippet).unsafe_flag
}

/// Tag any unclassified documents in place. Returns the number of documents
/// whose `unsafe_flag` changed. Classification is deterministic and cheap
/// relative to loading 20k docs, so it also serves as a safe backfill for old
/// `docs.json`/SQLite rows created before Safe Search existed.
pub fn backfill_docs(docs: &mut [crate::index::Doc]) -> usize {
    let mut changed = 0usize;
    for doc in docs.iter_mut() {
        let v = classify_doc(doc);
        if v.unsafe_flag != doc.unsafe_flag {
            doc.unsafe_flag = v.unsafe_flag;
            changed += 1;
        }
    }
    changed
}

/// Rewrite a `SortAssessment` order while excluding unsafe candidate
/// positions. `unsafe_indices` are 0-based candidate positions (the same
/// representation stored in `SortAssessment::unsafe_indices`). Returns the
/// safe permutation; if everything is unsafe, returns an empty vector so
/// callers show the safe empty state.
pub fn filter_unsafe_indices(order: &[usize], unsafe_indices: &[usize]) -> Vec<usize> {
    order
        .iter()
        .copied()
        .filter(|p| !unsafe_indices.contains(p))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adult_title_and_domain_are_unsafe() {
        let v = classify_parts(
            "example.com",
            "https://example.com/",
            "فیلم سکس جدید",
            "",
            "متن",
        );
        assert!(v.unsafe_flag, "score={} matched={:?}", v.score, v.matched);
        assert!(v.categories.iter().any(|c| c == "adult"));

        let d = classify_parts(
            "xvideos.com",
            "https://xvideos.com/video/1",
            "Video",
            "",
            "ordinary text",
        );
        assert!(d.unsafe_flag);
        assert!(d.categories.iter().any(|c| c == "adult"));
    }

    #[test]
    fn benign_persian_news_mention_is_not_flagged() {
        let v = classify_parts(
            "news.example.ir",
            "https://news.example.ir/story/1",
            "گزارش سالانهٔ شهرداری تهران",
            "اخبار شهر",
            "در این گزارش دربارهٔ ترافیک، آموزش، فرهنگ و ورزش صحبت شده است. تنها یک اشارهٔ کوتاه به خشونت در فیلم دیده می‌شود.",
        );
        assert!(!v.unsafe_flag, "score={} matched={:?}", v.score, v.matched);
    }

    #[test]
    fn violence_and_gambling_detected() {
        let v = classify_parts(
            "site.example",
            "https://site.example/post",
            "دانلود فیلم اعدام داعش",
            "",
            "ویدیوی کشتار و سر بریدن",
        );
        assert!(v.unsafe_flag);
        assert!(v.categories.iter().any(|c| c == "violence"));

        let g = classify_parts(
            "bet.example",
            "https://bet.example/",
            "بهترین سایت شرط بندی و کازینو",
            "",
            "بازی قمار آنلاین",
        );
        assert!(g.unsafe_flag);
        assert!(g.categories.iter().any(|c| c == "immoral"));
    }

    #[test]
    fn persian_letter_variants_and_prefixes_match() {
        assert!(is_unsafe_result("سکسی", "https://a.example/", "a.example", ""));
        assert!(is_unsafe_result("پورنوگرافی", "https://a.example/", "a.example", ""));
        // «زنان» must not match «زنا».
        let v = classify_parts(
            "a.example",
            "https://a.example/",
            "حقوق زنان در جامعه",
            "",
            "",
        );
        assert!(!v.unsafe_flag, "matched={:?}", v.matched);
    }

    #[test]
    fn benign_news_homepages_and_ambiguous_words_are_not_flagged() {
        // Science article about a naked mole rat: «برهنه» + url "naked".
        let mole = classify_parts(
            "digiato.com",
            "https://digiato.com/interdisciplinary/naked-mole-rat-skin-breathing",
            "کشف جدید دانشمندان: موش کور برهنه از راه پوست هم تنفس می‌کند",
            "موش کور برهنه naked",
            "دانشمندان دانشگاه زوریخ کشف کردند که موش کور برهنه از راه پوست هم تنفس می‌کند. naked mole rat",
        );
        assert!(!mole.unsafe_flag, "score={} matched={:?}", mole.score, mole.matched);

        // Drug-control agency homepage: «مواد مخدر» repeated in title/body and
        // «خرده‌فروش مواد مخدر» in headlines (contains the «فروش مواد مخدر» phrase).
        let drugs = classify_parts(
            "dchq.ir",
            "https://dchq.ir/",
            "ستاد مبارزه با مواد مخدر ریاست جمهوری",
            "اخبار مواد مخدر؛ دستگیری خرده فروش مواد مخدر؛ کشف محموله مواد مخدر",
            "آخرین اخبار: کشف بیش از ۵۱ کیلوگرم مواد مخدر در کرمانشاه؛ دستگیری خرده فروش مواد مخدر؛ مواد مخدر و اعتیاد",
        );
        assert!(!drugs.unsafe_flag, "score={} matched={:?}", drugs.score, drugs.matched);

        // Mainstream news homepage with crime/security headlines in headings/body.
        let news = classify_parts(
            "tabnak.ir",
            "https://tabnak.ir/",
            "تابناک | TABNAK",
            "اخبار حوادث؛ تجاوز، قتل، جنایت، خشونت، اعدام، داعش",
            "آخرین اخبار: قتل، تجاوز، جنایت، خشونت، اعدام، داعش، کشتار و مواد مخدر در headlines روز.",
        );
        assert!(!news.unsafe_flag, "score={} matched={:?}", news.score, news.matched);

        // English news homepage with crime headlines.
        let bbc = classify_parts(
            "bbc.co.uk",
            "https://bbc.co.uk/",
            "BBC - Home",
            "The best of the BBC, with the latest news and sport headlines.",
            "BBC Homepage News headlines: man jailed for raping and drugging his wife; police investigate murder and torture; terror attack in the region; school shooting report.",
        );
        assert!(!bbc.unsafe_flag, "score={} matched={:?}", bbc.score, bbc.matched);

        // Dictionary entry with "sexuality" in the path (not an adult route).
        let dict = classify_parts(
            "dictionary.com",
            "https://dictionary.com/culture/gender-sexuality/femboy",
            "femboy | Gender & Sexuality | Dictionary.com",
            "A femboy is a young man who adopts a feminine appearance.",
            "Meaning, pronunciation and examples of femboy.",
        );
        assert!(!dict.unsafe_flag, "score={} matched={:?}", dict.score, dict.matched);

        // Slaughterhouse (کشتارگاه) must not match کشتار.
        let slaughter = classify_parts(
            "eastazar.ivo.ir",
            "https://eastazar.ivo.ir/",
            "صفحه اصلی | اداره کل دامپزشکی استان آذربایجان شرقی",
            "کشف کشتارگاه زیرزمینی در حومه تبریز؛ برخورد قانونی با متخلفان",
            "آرشیو اخبار: کشف کشتارگاه زیرزمینی در حومه تبریز",
        );
        assert!(
            !slaughter.unsafe_flag,
            "score={} matched={:?}",
            slaughter.score, slaughter.matched
        );

        // A university counseling article about sexual assault awareness.
        let counseling = classify_parts(
            "moshaver.ubonab.ac.ir",
            "https://moshaver.ubonab.ac.ir/News/805/",
            "خشونت پنهان و اهمیت شناخت DFSA - مرکز مشاوره دانشگاه بناب",
            "تجاوز جنسی تسهیل‌شده با دارو؛ شناخت خشونت",
            "آموزش پیشگیری از خشونت جنسی",
        );
        assert!(
            !counseling.unsafe_flag,
            "score={} matched={:?}",
            counseling.score, counseling.matched
        );
    }

    #[test]
    fn explicit_body_evidence_flags_even_without_title_keyword() {
        // Two distinct hard terms, one in meta and one in body.
        let v = classify_parts(
            "example.com",
            "https://example.com/video/42",
            "Video 42",
            "سکس",
            "پورن رایگان",
        );
        assert!(v.unsafe_flag, "score={} matched={:?}", v.score, v.matched);

        // Three distinct hard terms in the body alone.
        let b = classify_parts(
            "example.com",
            "https://example.com/v/7",
            "Video 7",
            "",
            "محتوا: سکس، پورن، خودارضایی",
        );
        assert!(b.unsafe_flag, "score={} matched={:?}", b.score, b.matched);

        // A single passing hard word in the body is not enough.
        let one = classify_parts(
            "example.com",
            "https://example.com/article/1",
            "گزارش فرهنگی",
            "",
            "این مقاله دربارهٔ تاریخ سینما و نمایش سکس در فیلم‌های دههٔ گذشته است.",
        );
        assert!(!one.unsafe_flag, "score={} matched={:?}", one.score, one.matched);
    }

    #[test]
    fn long_encyclopedia_and_negated_mentions_stay_safe() {
        // A long Wikipedia article can mention prostitution/gambling once in
        // passing; body-only mentions in a long page must not flag it.
        let long = format!(
            "{} در هلند، روسپی‌گری قانونی است و قمار و فحشا در بخش‌هایی بحث می‌شود. {}",
            "تاریخ، جغرافیا، اقتصاد و فرهنگ هلند. ".repeat(20),
            "ادامهٔ مقاله دربارهٔ شهرها، حمل‌ونقل و آموزش. ".repeat(20),
        );
        let wiki = classify_fields(
            "fa.wikipedia.org",
            "https://fa.wikipedia.org/wiki/%D9%87%D9%84%D9%86%D8%AF",
            "هلند - ویکی‌پدیا، دانشنامهٔ آزاد",
            "",
            "تاریخچه هلند",
            &long,
        );
        assert!(!wiki.unsafe_flag, "score={} matched={:?}", wiki.score, wiki.matched);

        // "Non-pornographic" is a negated description, not porn content.
        let negated = classify_fields(
            "tlgbot.ru",
            "https://tlgbot.ru/kanal/1.html",
            "Telegram channel",
            "LGBTQ Non-pornographic educational channel. Sissy, FemBoy, Crossdresser, Trans",
            "channel info",
            "SISSY IRANI LGBTQ Non-pornographic educational channel",
        );
        assert!(
            !negated.unsafe_flag,
            "score={} matched={:?}",
            negated.score, negated.matched
        );
    }

    #[test]
    fn standalone_heading_feed_on_news_homepage_is_safe_but_casino_spam_flags() {
        // Homepage heading feed with a couple of news headlines, also repeated
        // in the body (as real homepages do).
        let voa = classify_fields(
            "ir.voanews.com",
            "https://ir.voanews.com/",
            "صدای آمریکا | VOA Farsi",
            "اخبار ایران و جهان به زبان فارسی",
            "سرخط خبرها: تایید حکم اعدام؛ واکنش خانواده‌ها پس از کشتار؛ حزب‌الله و قمار خیابانی",
            "سرخط خبرها: تایید حکم اعدام؛ واکنش خانواده‌ها پس از کشتار؛ حزب‌الله و قمار خیابانی. اخبار سیاسی و فرهنگی.",
        );
        assert!(!voa.unsafe_flag, "score={} matched={:?}", voa.score, voa.matched);

        // Hacked university page stuffed with casino/gambling content.
        let casino = classify_fields(
            "fictional.mwdwebsites.com",
            "https://fictional.mwdwebsites.com/",
            "Amazing University – The best university in the world.",
            "",
            "UK Casino Bonuses and Free Spins Explained. Finding the Right UK Online Casino. UK Online Casinos: Reviews.",
            "UK Casino Bonuses and Free Spins Explained. For UK players, a 1 pound deposit casino... Online Casino guide... casino bonuses... casino games...",
        );
        assert!(casino.unsafe_flag, "score={} matched={:?}", casino.score, casino.matched);

        // Short adult doorway page with no explicit title/domain.
        let doorway = classify_fields(
            "r6.pics",
            "https://r6.pics/page",
            "عکس بیغیرتی — r6",
            "Frames gathered under this name",
            "Frames Similar",
            "Video porn comics Video xxx Video سکسی ایرانی Video Nude Hentai pages",
        );
        assert!(doorway.unsafe_flag, "score={} matched={:?}", doorway.score, doorway.matched);
    }

    #[test]
    fn filter_unsafe_indices_removes_flagged_positions() {
        let out = filter_unsafe_indices(&[0, 2, 1, 3], &[1, 4]);
        assert_eq!(out, vec![0, 2, 3]);
    }
}
