//! Query intelligence: intent, language, topic, transliteration, acronyms,
//! near-duplicate title detection and query-facing suggestions.
//!
//! This module is deliberately network-free and deterministic so it can run
//! on every query and be unit tested.

use crate::lexicon::{canonical_key, Lexicon};
use crate::tokenizer::tokenize;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Intent {
    Navigational,
    Informational,
    Transactional,
    News,
    HowTo,
    Local,
    Definition,
    Unknown,
}

impl Intent {
    pub fn fa(self) -> &'static str {
        match self {
            Intent::Navigational => "ناوبری",
            Intent::Informational => "اطلاعاتی",
            Intent::Transactional => "خرید/تراکنش",
            Intent::News => "خبری",
            Intent::HowTo => "آموزشی",
            Intent::Local => "محلی",
            Intent::Definition => "تعریف",
            Intent::Unknown => "نامشخص",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QueryIntel {
    pub normalized: String,
    pub terms: Vec<String>,
    pub intent: Option<Intent>,
    pub lang: String,
    pub topic: String,
    pub topic_scores: Vec<(String, f64)>,
    pub is_question: bool,
    pub has_operator: bool,
    pub wants_recent: bool,
    pub wants_price: bool,
    pub wants_download: bool,
    pub transliteration: String,
    pub acronyms: Vec<String>,
}

/// Classify the dominant search intent. Ordering matters: transactional and
/// how-to signals are more specific than generic informational queries.
pub fn detect_intent(terms: &[String]) -> Intent {
    if terms.is_empty() {
        return Intent::Unknown;
    }
    let set: HashSet<&str> = terms.iter().map(|s| s.as_str()).collect();
    let has_any = |list: &[&str]| list.iter().any(|w| set.contains(w) || terms.iter().any(|t| t == w));
    if has_any(&["خرید", "قیمت", "ارزان", "تخفیف", "سفارش", "بلیط", "بلیت", "رزرو", "buy", "price", "cheap", "discount", "order", "ticket", "booking"]) {
        return Intent::Transactional;
    }
    if has_any(&["چگونه", "چطور", "آموزش", "یادگیری", "راهنما", "how", "tutorial", "learn", "guide"]) {
        return Intent::HowTo;
    }
    if has_any(&["معنی", "تعریف", "چیست", "کیست", "meaning", "definition", "what", "who"]) {
        return Intent::Definition;
    }
    if has_any(&["اخبار", "خبر", "امروز", "جدید", "news", "new", "today"]) {
        return Intent::News;
    }
    if has_any(&["نزدیک", "آدرس", "شعبه", "ساعت", "شماره", "near", "address"]) {
        return Intent::Local;
    }
    // Brand-like single term (Latin host label or known lexicon key) is most
    // likely navigational; multi-term queries default to informational.
    if terms.len() == 1 {
        let t = &terms[0];
        if t.chars().all(|c| c.is_ascii_alphanumeric()) || t.chars().count() <= 12 {
            return Intent::Navigational;
        }
    }
    Intent::Informational
}

/// Lightweight language detection from query characters.
pub fn detect_lang(query: &str) -> String {
    let mut fa_specific = 0usize;
    let mut arabic_script = 0usize;
    let mut latin = 0usize;
    for c in query.chars() {
        if ('\u{0600}'..='\u{06FF}').contains(&c) {
            arabic_script += 1;
            if matches!(c, 'ی' | 'ک' | 'پ' | 'چ' | 'ژ' | 'گ') {
                fa_specific += 1;
            }
        } else if c.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    if fa_specific > 0 && arabic_script >= latin {
        "fa".into()
    } else if latin > arabic_script {
        "en".into()
    } else if arabic_script > 0 {
        "ar".into()
    } else {
        "und".into()
    }
}

/// Infer a topic bucket from the bilingual lexicon's topic labels.
pub fn infer_topic(terms: &[String], lexicon: &Lexicon) -> (String, Vec<(String, f64)>) {
    let mut scores: BTreeMap<String, f64> = BTreeMap::new();
    for (i, t) in terms.iter().enumerate() {
        let weight = 1.0 + (terms.len() - i.min(terms.len())) as f64 * 0.15;
        if let Some(e) = lexicon.get(t) {
            if !e.topic.is_empty() {
                *scores.entry(e.topic.clone()).or_insert(0.0) += weight;
            }
            for rel in &e.related {
                if let Some(re) = lexicon.get(rel) {
                    if !re.topic.is_empty() {
                        *scores.entry(re.topic.clone()).or_insert(0.0) += 0.35 * weight;
                    }
                }
            }
        }
    }
    let mut list: Vec<(String, f64)> = scores.into_iter().collect();
    list.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0)));
    let topic = list.first().map(|(t, _)| t.clone()).unwrap_or_default();
    (topic, list)
}

/// Uppercase ASCII acronyms in the raw query (2..=6 chars), deduped in order.
pub fn extract_acronyms(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    for word in query.split_whitespace() {
        let w = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        if (2..=6).contains(&w.chars().count())
            && w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && w.chars().any(|c| c.is_ascii_uppercase())
            && !out.iter().any(|x| x == w)
        {
            out.push(w.to_string());
        }
    }
    out
}

/// Analyze a raw query for intent/topic/language metadata.
pub fn analyze(query: &str, lexicon: &Lexicon) -> QueryIntel {
    let terms = tokenize(query);
    let lower = query.to_ascii_lowercase();
    let (topic, topic_scores) = infer_topic(&terms, lexicon);
    let wants_recent = terms.iter().any(|t| matches!(t.as_str(), "اخبار" | "خبر" | "جدید" | "امروز" | "news" | "new" | "today"));
    let wants_price = terms.iter().any(|t| matches!(t.as_str(), "قیمت" | "خرید" | "ارزان" | "تخفیف" | "price" | "buy" | "cheap"));
    let wants_download = terms.iter().any(|t| matches!(t.as_str(), "دانلود" | "download" | "اپ" | "app"));
    let is_question = query.contains('؟') || query.contains('?') || terms.iter().any(|t| matches!(t.as_str(), "چیست" | "کیست" | "چگونه" | "چطور" | "what" | "who" | "how"));
    let has_operator = lower.contains("site:") || lower.contains("intitle:") || lower.contains("inurl:") || lower.contains("filetype:") || lower.contains("lang:") || lower.contains("topic:") || lower.contains("before:") || lower.contains("after:") || query.contains('"') || query.split_whitespace().any(|w| w.starts_with('-') && w.len() > 1);
    let acronyms = extract_acronyms(query);
    QueryIntel {
        normalized: terms.join(" "),
        intent: Some(detect_intent(&terms)),
        lang: detect_lang(query),
        topic,
        topic_scores,
        is_question,
        has_operator,
        wants_recent,
        wants_price,
        wants_download,
        transliteration: transliterate_fa(query),
        acronyms,
        terms,
    }
}

/// Persian -> Latin transliteration used for pinglish/domain matching and
/// search-link sharing. Not a translation; purely phonetic.
pub fn transliterate_fa(input: &str) -> String {
    let mut out = String::new();
    for c in input.chars() {
        let s = match c {
            'آ' | 'ا' | 'أ' | 'إ' | 'ٱ' => "a",
            'ب' => "b",
            'پ' => "p",
            'ت' => "t",
            'ث' => "s",
            'ج' => "j",
            'چ' => "ch",
            'ح' => "h",
            'خ' => "kh",
            'د' => "d",
            'ذ' => "z",
            'ر' => "r",
            'ز' => "z",
            'ژ' => "zh",
            'س' => "s",
            'ش' => "sh",
            'ص' => "s",
            'ض' => "z",
            'ط' => "t",
            'ظ' => "z",
            'ع' => "a",
            'غ' => "gh",
            'ف' => "f",
            'ق' => "gh",
            'ک' | 'ك' => "k",
            'گ' => "g",
            'ل' => "l",
            'م' => "m",
            'ن' => "n",
            'و' | 'ؤ' => "v",
            'ه' | 'ة' => "h",
            'ی' | 'ي' | 'ئ' => "y",
            '\u{200C}' | ' ' | '-' => "-",
            c if c.is_ascii_alphanumeric() => {
                out.push(c.to_ascii_lowercase());
                continue;
            }
            _ => "",
        };
        out.push_str(s);
    }
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    out.trim_matches('-').to_string()
}

/// Acronym expansions learned from the lexicon (e.g. `ai` -> هوش مصنوعی).
pub fn acronym_expansions(terms: &[String], lexicon: &Lexicon) -> Vec<String> {
    let mut out = Vec::new();
    for t in terms {
        if t.chars().count() <= 6 && t.chars().all(|c| c.is_ascii_alphanumeric()) {
            for x in lexicon.expansions(t) {
                if !out.iter().any(|y: &String| canonical_key(y) == canonical_key(&x)) {
                    out.push(x);
                }
            }
        }
    }
    out
}

/// Normalized token fingerprint for duplicate-title detection.
pub fn title_fingerprint(title: &str) -> Vec<String> {
    let mut t = tokenize(title);
    t.retain(|x| !x.chars().all(|c| c.is_ascii_digit()));
    t.sort();
    t.dedup();
    t
}

/// Near-duplicate title check (same domain only callers should compare).
pub fn near_duplicate_title(a: &str, b: &str) -> bool {
    let fa = title_fingerprint(a);
    let fb = title_fingerprint(b);
    if fa.is_empty() || fb.is_empty() {
        return false;
    }
    if fa == fb {
        return true;
    }
    if fa.len().min(fb.len()) < 4 {
        return false;
    }
    let sa: HashSet<&String> = fa.iter().collect();
    let sb: HashSet<&String> = fb.iter().collect();
    let inter = sa.intersection(&sb).count() as f64;
    let union = sa.union(&sb).count() as f64;
    union > 0.0 && inter / union >= 0.82
}

/// Suggest topic-based refinements for a query (used by API/UI chips).
pub fn topic_refinements(intel: &QueryIntel, lexicon: &Lexicon, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    if !intel.topic.is_empty() {
        out.push(format!("topic:{}", intel.topic));
    }
    for t in &intel.terms {
        for rel in lexicon.related(t) {
            if out.len() >= limit {
                break;
            }
            if !out.iter().any(|x| canonical_key(x) == canonical_key(&rel)) {
                out.push(rel);
            }
        }
        for syn in lexicon.expansions(t) {
            if out.len() >= limit {
                break;
            }
            if !out.iter().any(|x| canonical_key(x) == canonical_key(&syn)) {
                out.push(syn);
            }
        }
    }
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intents_are_classified() {
        assert_eq!(detect_intent(&["خرید".into(), "گوشی".into()]), Intent::Transactional);
        assert_eq!(detect_intent(&["آموزش".into(), "پایتون".into()]), Intent::HowTo);
        assert_eq!(detect_intent(&["معنی".into(), "زندگی".into()]), Intent::Definition);
        assert_eq!(detect_intent(&["اخبار".into(), "امروز".into()]), Intent::News);
        assert_eq!(detect_intent(&["دیجیاتو".into()]), Intent::Navigational);
        assert_eq!(detect_intent(&["تاریخ".into(), "ایران".into()]), Intent::Informational);
    }

    #[test]
    fn topic_and_language_inference() {
        let lex = Lexicon::seed();
        let intel = analyze("خرید گوشی موبایل", &lex);
        assert_eq!(intel.topic, "فناوری");
        assert_eq!(intel.lang, "fa");
        assert_eq!(intel.intent, Some(Intent::Transactional));
        assert!(intel.wants_price);
        assert!(!intel.is_question);
        let en = analyze("quantum physics", &lex);
        assert_eq!(en.lang, "en");
    }

    #[test]
    fn transliteration_is_phonetic_and_stable() {
        assert_eq!(transliterate_fa("دانشگاه"), "danshgah");
        assert_eq!(transliterate_fa("دیجیاتو"), "dyjyatv");
        assert!(transliterate_fa("سلام دنیا").starts_with("slam"));
    }

    #[test]
    fn duplicate_titles_are_detected() {
        assert!(near_duplicate_title(
            "قیمت گوشی سامسونگ گلکسی",
            "قیمت گوشی گلکسی سامسونگ"
        ));
        assert!(!near_duplicate_title("قیمت گوشی", "اخبار امروز"));
        assert!(!near_duplicate_title("", "x"));
    }

    #[test]
    fn acronyms_survive_lowercase_tokenization() {
        let lex = Lexicon::seed();
        let intel = analyze("AI و GPT4 در پایتون", &lex);
        assert_eq!(intel.acronyms, vec!["AI", "GPT4"]);
        assert_eq!(extract_acronyms("rust و ai"), Vec::<String>::new());
        assert_eq!(extract_acronyms("Rust و AI"), vec!["AI"]);
    }

    #[test]
    fn question_detection_and_refinements() {
        let lex = Lexicon::seed();
        let intel = analyze("هوش مصنوعی چیست؟", &lex);
        assert!(intel.is_question);
        assert_eq!(intel.intent, Some(Intent::Definition));
        assert!(!topic_refinements(&intel, &lex, 5).is_empty());
    }
}
