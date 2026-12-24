//! Multilingual text normalization + tokenization (Phase 1 core).
//!
//! Rules (see REBUILD.md §C, A41–A65):
//! - Unicode lowercase, NFC-ish folding of Arabic/Persian letter variants
//!   (ي→ی، ك→ک، ة→ه، ؤ→و، ئ→ی، ٱ→ا، ى→ی)
//! - Tatweel (ـ) and vowel diacritics (harakat) removed
//! - Persian/Arabic digits folded to ASCII digits
//! - ZWNJ (نیم‌فاصله, U+200C): dual indexing — both split parts and the
//!   joined form are emitted, so `می‌خواهم`, `میخواهم` and `می خواهم` all match.

/// Fold one character according to the normalization rules.
/// Returns `None` for characters that are dropped entirely.
fn fold_char(c: char) -> Option<char> {
    match c {
        // Tatweel / kashida
        '\u{0640}' => None,
        // Arabic vowel marks (harakat) + superscript alef
        '\u{064B}'..='\u{0652}' | '\u{0670}' => None,
        // Letter unification Arabic -> Persian forms
        '\u{064A}' => Some('\u{06CC}'), // ي -> ی
        '\u{0643}' => Some('\u{06A9}'), // ك -> ک
        '\u{0629}' => Some('\u{0647}'), // ة -> ه
        '\u{0624}' => Some('\u{0648}'), // ؤ -> و
        '\u{0626}' => Some('\u{06CC}'), // ئ -> ی
        '\u{0627}' => Some('\u{0627}'), // ا (ٱ U+0671 -> ا)
        '\u{0671}' => Some('\u{0627}'), // ٱ -> ا
        '\u{0649}' => Some('\u{06CC}'), // ى -> ی
        // Persian digits ۰-۹
        '\u{06F0}'..='\u{06F9}' => Some((b'0' + (c as u32 - 0x06F0) as u8) as char),
        // Arabic-Indic digits ٠-٩
        '\u{0660}'..='\u{0669}' => Some((b'0' + (c as u32 - 0x0660) as u8) as char),
        _ => Some(c),
    }
}

/// Normalize a string: NFKC (canonical compatibility forms, including
/// Arabic Presentation Forms `ﺑﻪ` -> `به`), lowercase, and per-character
/// folding (ZWNJ preserved).
pub fn normalize(input: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let folded: String = input.nfkc().collect();
    let mut out = String::with_capacity(folded.len());
    for c in folded.chars() {
        for lc in c.to_lowercase() {
            if let Some(f) = fold_char(lc) {
                out.push(f);
            }
        }
    }
    out
}

/// Conservative light stemming, applied identically at index and query time
/// so morphological variants meet in the middle:
/// - Persian suffixes: هایی، های، ها، ترین، تر (only when ≥3 chars remain)
/// - English: -ing (with degemination: running→run, programming→program),
///   -ed, -es, plural -s
pub fn stem(token: &str) -> String {
    // Bare suffix tokens (from ZWNJ splits like گوشی‌های) carry no content.
    if matches!(token, "های" | "ها" | "هایی" | "ترین") {
        return String::new();
    }
    let t = token.to_string();
    // Persian suffixes, longest first.
    for suf in ["هایی", "های", "ها", "ترین"] {
        if let Some(stripped) = t.strip_suffix(suf) {
            if stripped.chars().count() >= 3 {
                return stripped.to_string();
            }
        }
    }
    if t.chars().count() >= 6
        && t.ends_with("تر")
        && !t.ends_with("متر")
        && !t.ends_with("لیتر")
    {
        let stripped = &t[..t.len() - "تر".len()];
        if stripped.chars().count() >= 3 {
            return stripped.to_string();
        }
    }
    // English rules (ASCII tokens only).
    if t.is_ascii() {
        if let Some(stripped) = t.strip_suffix("ing") {
            if stripped.len() >= 4 {
                let mut s = stripped.to_string();
                let bytes = s.as_bytes();
                if bytes.len() >= 2 && bytes[bytes.len() - 1] == bytes[bytes.len() - 2] {
                    s.pop();
                }
                return s;
            }
        }
        if let Some(stripped) = t.strip_suffix("ed") {
            if stripped.len() >= 4 {
                return stripped.to_string();
            }
        }
        if let Some(stripped) = t.strip_suffix("es") {
            if stripped.len() >= 4 {
                return stripped.to_string();
            }
        }
        if let Some(stripped) = t.strip_suffix('s') {
            if stripped.len() >= 4 && !t.ends_with("ss") {
                return stripped.to_string();
            }
        }
    }
    t
}

fn push_plain_tokens(s: &str, out: &mut Vec<String>) {
    let mut cur = String::new();
    for c in s.chars() {
        if c.is_alphanumeric() {
            cur.push(c);
        } else if !cur.is_empty() {
            let s = stem(&cur);
            if !s.is_empty() {
                out.push(s);
            }
            cur.clear();
        }
    }
    if !cur.is_empty() {
        let s = stem(&cur);
        if !s.is_empty() {
            out.push(s);
        }
    }
}

/// Stopwords for long natural-language queries (fa/ar/en). Applied at query
/// time only, and only when the query is long — short queries keep every token.
pub fn is_stopword(token: &str) -> bool {
    let t: String = token.chars().filter(|&c| c != '\u{200C}').collect();
    matches!(
        t.as_str(),
        // Persian question/function words (post-folding, post-stem forms)
        "چیست" | "چگونه" | "چطور" | "چطوری" | "چرا" | "آیا" | "چه" | "کی" | "کجا" | "کدام" | "چهچیز"
        | "یاد" | "بگیرم" | "بگیری" | "بیاموزم" | "کنم" | "بده" | "بگو" | "چیه"
        | "می" | "شود" | "میشود" | "است" | "هست" | "داریم" | "دار" | "ما" | "من" | "تو" | "را" | "به" | "از"
        | "در" | "که" | "این" | "آن" | "با" | "بر" | "برای" | "تا" | "هم" | "نیز"
        // English
        | "what" | "how" | "why" | "when" | "where" | "which" | "who" | "is" | "are"
        | "the" | "a" | "an" | "of" | "in" | "on" | "to" | "and" | "or" | "do" | "does"
        | "can" | "should" | "would" | "tell" | "me" | "about"
    )
}

/// Tokenize text for the word-association learner: ZWNJ chunks emit only
/// their joined canonical form. Split parts such as «ونقل» (حمل‌ونقل),
/// «وکار» (کسب‌وکار) or «گوید» (می‌گوید) are search-useful dual-index tokens
/// but would otherwise dominate the learned network as fake associations.
pub fn tokenize_joined(input: &str) -> Vec<String> {
    let normalized = normalize(input);
    let mut out = Vec::new();
    for chunk in normalized.split_whitespace() {
        let joined: String = chunk.chars().filter(|&c| c != '\u{200C}').collect();
        push_plain_tokens(&joined, &mut out);
    }
    out
}

/// Tokenize text into index terms. ZWNJ-joined chunks emit both their
/// parts and the joined form.
pub fn tokenize(input: &str) -> Vec<String> {
    let normalized = normalize(input);
    let mut out = Vec::new();
    for chunk in normalized.split_whitespace() {
        if chunk.contains('\u{200C}') {
            // Split form: می‌خواهم -> می, خواهم
            for part in chunk.split('\u{200C}') {
                push_plain_tokens(part, &mut out);
            }
            // Joined form: می‌خواهم -> میخواهم
            let joined: String = chunk.chars().filter(|&c| c != '\u{200C}').collect();
            push_plain_tokens(&joined, &mut out);
        } else {
            push_plain_tokens(chunk, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zwnj_dual_indexing() {
        let t = tokenize("می‌خواهم پایتون یاد بگیرم");
        assert!(t.contains(&"می".to_string()), "{t:?}");
        assert!(t.contains(&"خواهم".to_string()), "{t:?}");
        assert!(t.contains(&"میخواهم".to_string()), "{t:?}");
        assert!(t.contains(&"پایتون".to_string()), "{t:?}");
    }

    #[test]
    fn joined_tokenization_avoids_zwnj_fragment_noise() {
        let t = tokenize_joined("می‌گوید حمل‌ونقل کسب‌وکار برنامه‌نویسی");
        assert_eq!(t, vec!["میگوید", "حملونقل", "کسبوکار", "برنامهنویسی"]);
        assert!(!t.iter().any(|x| x == "ونقل" || x == "وکار" || x == "گوید"));
    }

    #[test]
    fn arabic_presentation_forms_normalize_to_standard_letters() {
        // Isolated/initial/medial/final Arabic presentation glyphs (common in
        // old Arabic/Persian CMS exports) must meet standard Persian tokens.
        assert_eq!(tokenize("اﻧﺘﻘﺎل ﺳﺎﯾﺖ"), tokenize("انتقال سایت"));
        assert_eq!(tokenize("ﺑﻪ ﻧﻈﺮ"), tokenize("به نظر"));
    }

    #[test]
    fn arabic_letters_fold_to_persian() {
        // كتاب written with Arabic ك must tokenize like کتاب with Persian ک
        let ar = tokenize("كتابخانه");
        let fa = tokenize("کتابخانه");
        assert_eq!(ar, fa);
        assert_eq!(tokenize("يادگيري"), tokenize("یادگیری").iter().cloned().collect::<Vec<_>>().into_iter().collect::<Vec<_>>());
    }

    #[test]
    fn diacritics_and_tatweel_removed() {
        // كِتابٌ with harakat vs plain
        assert_eq!(tokenize("كِتابٌ"), tokenize("کتاب"));
        assert_eq!(tokenize("کتـــاب"), tokenize("کتاب"));
    }

    #[test]
    fn persian_digits_fold() {
        assert_eq!(tokenize("سال ۱۴۰۳"), vec!["سال", "1403"]);
        assert_eq!(tokenize("سال ١٤٠٣"), vec!["سال", "1403"]);
    }

    #[test]
    fn light_stemming_fa_en() {
        assert_eq!(tokenize("کتابها"), vec!["کتاب"]);
        // ZWNJ dual indexing: گوشی (split) + گوشی (joined, stemmed) — های dropped.
        assert_eq!(tokenize("گوشی‌های جدید"), vec!["گوشی", "گوشی", "جدید"]);
        assert_eq!(tokenize("programming"), vec!["program"]);
        assert_eq!(tokenize("running programs"), vec!["run", "program"]);
        assert_eq!(tokenize("books"), vec!["book"]);
        // Short words untouched
        assert_eq!(tokenize("Rust و پایتون"), vec!["rust", "و", "پایتون"]);
    }

    #[test]
    fn stopwords_for_long_queries() {
        assert!(is_stopword("چگونه"));
        assert!(is_stopword("چیست"));
        assert!(is_stopword("what"));
        assert!(!is_stopword("پایتون"));
        assert!(!is_stopword("هوش"));
    }

    #[test]
    fn latin_lowercase_and_punct() {
        assert_eq!(tokenize("Hello, Rust!"), vec!["hello", "rust"]);
    }

    #[test]
    fn persian_comparative_suffix_and_units() {
        assert_eq!(tokenize("بزرگتر"), vec!["بزرگ"]);
        assert_eq!(tokenize("سریعتر"), vec!["سریع"]);
        assert_eq!(tokenize("کیلومتر"), vec!["کیلومتر"]);
        assert_eq!(tokenize("میلیلیتر"), vec!["میلیلیتر"]);
    }

    #[test]
    fn zwnj_stopwords_match_split_and_joined_forms() {
        assert!(is_stopword("می‌شود"));
        assert!(is_stopword("میشود"));
        assert!(is_stopword("شود"));
        assert!(is_stopword("چه‌چیز"));
    }
}
