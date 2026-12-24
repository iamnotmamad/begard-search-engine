//! MWMBl-inspired match-feature ranker.
//!
//! Ported/adapted from the open-source Mwmbl search engine
//! (`mwmbl_core/src/rank.rs`): for each candidate document compute per-field
//! match features (title, extract, domain, tokenized domain, URL path) —
//! how many query terms matched, how long the matched prefix is relative to
//! the whole query, and how early in the field the match ends — then combine
//! them with field weights, a URL-length penalty and a majority-terms gate.
//!
//! The intuition: a match where the *whole* query (or most of it) appears
//! early in the title/domain is far stronger than a long page that happens to
//! contain the query tokens scattered at the end of its URL/body. This is
//! complementary to BM25F's term-frequency scoring and Begard's proximity
//! features, and it is cheap enough to apply to the top candidate window.

/// Base of the match-length penalty: a 2x shorter partial match halves the
/// score (`MATCH_EXPONENT^(match_length - total_possible_length)`), the same
/// constant Mwmbl uses.
const MATCH_EXPONENT: f64 = 2.0;
/// Exponential penalty for long URLs (Mwmbl `SCORE_LENGTH_PENALTY`).
const URL_LENGTH_PENALTY: f64 = 0.04;
/// Field weights from Mwmbl's heuristic ranker.
const TITLE_WEIGHT: f64 = 4.0;
const EXTRACT_WEIGHT: f64 = 1.0;
const DOMAIN_WEIGHT: f64 = 2.0;
const DOMAIN_TOKENIZED_WEIGHT: f64 = 2.0;
const PATH_WEIGHT: f64 = 1.0;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MatchFeatures {
    /// 1-based character index where the last first-occurrence match ended
    /// (smaller = matches happen earlier in the field).
    pub last_match_char: f64,
    /// Total characters matched across distinct query terms.
    pub match_length: f64,
    /// Sum of all query term character lengths (the maximum possible).
    pub total_possible_match_length: f64,
    /// `2^(match_length - total_possible) / last_match_char`.
    pub match_score: f64,
    /// Number of distinct query terms found in the field.
    pub match_terms: f64,
    /// `match_terms / num_terms`.
    pub match_term_proportion: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DocFeatures {
    pub title: MatchFeatures,
    pub extract: MatchFeatures,
    pub domain: MatchFeatures,
    pub domain_tokenized: MatchFeatures,
    pub path: MatchFeatures,
    /// Best distinct-term count across all fields.
    pub match_terms: f64,
    pub num_terms: f64,
    /// Effective URL length used in the length penalty.
    pub url_len: f64,
    /// Final combined heuristic score (0 when the majority gate fails).
    pub score: f64,
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Earliest end position (in chars, 1-based) of `term` in `field` at a word
/// boundary. When `complete` is false, the final query term may match a
/// prefix of a word (type-ahead / partial-word behavior from Mwmbl).
fn term_match_end(field: &[char], term: &[char], complete: bool) -> Option<usize> {
    if term.is_empty() || field.len() < term.len() {
        return None;
    }
    let last_start = field.len() - term.len();
    let mut i = 0usize;
    while i <= last_start {
        if i > 0 && is_word_char(field[i - 1]) {
            i += 1;
            continue;
        }
        if field[i..i + term.len()] == *term {
            let end = i + term.len();
            let after_ok = if complete {
                end >= field.len() || !is_word_char(field[end])
            } else {
                true
            };
            if after_ok {
                return Some(end);
            }
        }
        i += 1;
    }
    None
}

/// Compute Mwmbl-style match features for one field.
pub fn field_features(terms: &[Vec<char>], text: &str, complete: bool) -> MatchFeatures {
    let lower = text.to_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    let total_possible: f64 = terms.iter().map(|t| t.len() as f64).sum();
    let num_terms = terms.len().max(1) as f64;
    let mut match_length = 0.0f64;
    let mut last_match_char = 1.0f64;
    let mut matched = 0usize;
    for term in terms {
        if let Some(end) = term_match_end(&chars, term, complete) {
            matched += 1;
            match_length += term.len() as f64;
            if (end as f64) > last_match_char {
                last_match_char = end as f64;
            }
        }
    }
    let match_terms = matched as f64;
    let match_score = if matched > 0 {
        MATCH_EXPONENT.powf(match_length - total_possible) / last_match_char.max(1.0)
    } else {
        0.0
    };
    MatchFeatures {
        last_match_char,
        match_length,
        total_possible_match_length: total_possible,
        match_score,
        match_terms,
        match_term_proportion: match_terms / num_terms,
    }
}

/// Tokenize a domain for the domain-tokenized field (`www.digiato.com` →
/// `www digiato com`), so a query term matches a whole label early.
fn tokenize_domain(domain: &str) -> String {
    domain
        .chars()
        .map(|c| if c == '.' || c == '-' || c == '_' { ' ' } else { c })
        .collect()
}

/// Compute the adapted Mwmbl feature vector and heuristic score for a doc.
///
/// `complete` says whether each query term must end at a word boundary;
/// otherwise terms match as word prefixes (useful for partial queries).
/// `domain_score` is an optional 0..1 domain quality boost (e.g. derived
/// from inbound link authority); pass 0.0 for a neutral score.
pub fn score_document(
    terms: &[String],
    title: &str,
    extract: &str,
    domain: &str,
    path: &str,
    url_len: usize,
    complete: bool,
    domain_score: f64,
) -> DocFeatures {
    let terms_lower: Vec<Vec<char>> = terms
        .iter()
        .filter(|t| !t.is_empty())
        .map(|t| t.to_lowercase().chars().collect())
        .collect();
    if terms_lower.is_empty() {
        return DocFeatures::default();
    }
    let title_f = field_features(&terms_lower, title, complete);
    let extract_f = field_features(&terms_lower, extract, complete);
    let domain_f = field_features(&terms_lower, domain, complete);
    let domain_tok_text = tokenize_domain(domain);
    let domain_tok_f = field_features(&terms_lower, &domain_tok_text, complete);
    let path_f = field_features(&terms_lower, path, complete);

    let num_terms = terms_lower.len() as f64;
    let match_terms = title_f
        .match_terms
        .max(extract_f.match_terms)
        .max(domain_f.match_terms)
        .max(domain_tok_f.match_terms)
        .max(path_f.match_terms);

    // Mwmbl's majority-terms gate: a document must match more than half of
    // the query terms to earn a match score. Curated/exempt documents are
    // handled by the caller.
    let passes_gate = match_terms > num_terms / 2.0;
    let weighted = TITLE_WEIGHT * title_f.match_score
        + EXTRACT_WEIGHT * extract_f.match_score
        + DOMAIN_WEIGHT * domain_f.match_score
        + DOMAIN_TOKENIZED_WEIGHT * domain_tok_f.match_score
        + PATH_WEIGHT * path_f.match_score;
    let length_penalty = (-URL_LENGTH_PENALTY * url_len as f64).exp();
    let domain_factor = 0.1 + 0.9 * domain_score.clamp(0.0, 1.0);
    let score = if passes_gate && weighted > 0.0 {
        weighted * length_penalty * domain_factor
    } else {
        0.0
    };
    DocFeatures {
        title: title_f,
        extract: extract_f,
        domain: domain_f,
        domain_tokenized: domain_tok_f,
        path: path_f,
        match_terms,
        num_terms,
        url_len: url_len as f64,
        score,
    }
}

/// Split a URL into `(host, path)` without pulling in a URL parser.
pub fn split_url(url: &str) -> (&str, &str) {
    let after_scheme = match url.find("://") {
        Some(i) => &url[i + 3..],
        None => url,
    };
    match after_scheme.find('/') {
        Some(i) => {
            let host = &after_scheme[..i];
            let host = host.split('@').next_back().unwrap_or(host);
            let host = host.split(':').next().unwrap_or(host);
            (&after_scheme[..host.len().min(i)], &after_scheme[i..])
        }
        None => (after_scheme.split(':').next().unwrap_or(after_scheme), "/"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms(q: &[&str]) -> Vec<String> {
        q.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn early_full_title_match_beats_scattered_extract_match() {
        let t = terms(&["برنامه", "نویسی"]);
        // Full query early in title.
        let good = score_document(
            &t,
            "برنامه نویسی چیست",
            "",
            "example.ir",
            "/learn",
            30,
            true,
            0.0,
        );
        // Tokens scattered late in extract, weak title/domain/path.
        let weak = score_document(
            &t,
            "مطلب عمومی",
            &format!("{} برنامه {} نویسی", "x ".repeat(200), "y ".repeat(200)),
            "example.ir",
            "/some/deep/path/that/is/long/and/irrelevant",
            80,
            true,
            0.0,
        );
        assert!(good.title.match_score > weak.title.match_score);
        assert!(good.score > weak.score);
        assert!(good.score > 0.0);
    }

    #[test]
    fn majority_terms_gate_rejects_single_term_match_in_two_term_query() {
        let t = terms(&["python", "tutorial"]);
        // Only "python" matches: 1 of 2 terms -> fails majority gate.
        let one = score_document(&t, "Python", "", "python.org", "/", 20, true, 0.0);
        assert_eq!(one.match_terms, 1.0);
        assert_eq!(one.score, 0.0);
        // Both terms match -> passes.
        let both = score_document(
            &t,
            "Python tutorial for beginners",
            "",
            "python.org",
            "/tutorial",
            30,
            true,
            0.0,
        );
        assert_eq!(both.match_terms, 2.0);
        assert!(both.score > 0.0);
    }

    #[test]
    fn prefix_matching_for_incomplete_terms_and_boundaries() {
        let t = terms(&["prog"]);
        // Incomplete: prefix matches inside a word.
        let inc = score_document(&t, "programming guide", "", "x.ir", "/", 10, false, 0.0);
        assert!(inc.title.match_terms >= 1.0);
        // Complete: prefix doesn't match a longer word.
        let comp = score_document(&t, "programming guide", "", "x.ir", "/", 10, true, 0.0);
        assert_eq!(comp.title.match_terms, 0.0);
        // Complete still matches an exact word.
        let exact = score_document(&t, "prog notes", "", "x.ir", "/", 10, true, 0.0);
        assert!(exact.title.match_terms >= 1.0);
    }

    #[test]
    fn domain_tokenized_path_and_length_penalty() {
        let t = terms(&["digiato"]);
        let d = score_document(&t, "خبر", "", "www.digiato.com", "/tech", 30, true, 0.0);
        assert!(d.domain.match_terms >= 1.0);
        assert!(d.domain_tokenized.match_terms >= 1.0);
        // Long URL gets a smaller penalty factor than short URL.
        let short = score_document(&t, "digiato", "", "digiato.com", "/", 20, true, 0.0);
        let long = score_document(&t, "digiato", "", "digiato.com", "/", 120, true, 0.0);
        assert!(short.score > long.score);
        // Path match contributes too.
        let p = score_document(
            &terms(&["learn"]),
            "Home",
            "",
            "x.ir",
            "/learn/python",
            20,
            true,
            0.0,
        );
        assert!(p.path.match_terms >= 1.0);
        assert!(p.score > 0.0);
        let (host, path) = split_url("https://www.digiato.com/tech/news");
        assert_eq!(host, "www.digiato.com");
        assert_eq!(path, "/tech/news");
    }
}
