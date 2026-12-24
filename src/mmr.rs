//! Maximal Marginal Relevance (MMR) diversity re-ranking.
//!
//! Adapted from the open-source Mwmbl search engine
//! (`mwmbl/tinysearchengine/mmr_rank.py`): after relevance ranking, the top
//! window is re-ordered greedily so results that are near-duplicates or from
//! the same domain are softly demoted rather than dropped. Similarity is a
//! domain-dominant kernel: `w_domain * same_domain + (1 - w_domain) *
//! bag_of_words_cosine(title + extract)`. Relevance is rank-based and
//! scale-invariant, so this layer never needs raw BM25 magnitudes. Only the
//! bounded top window is diversified; the long tail keeps relevance order.

use crate::index::Doc;
use crate::tokenizer::tokenize;

/// Weight on relevance vs. diversity (1.0 = pure relevance, 0.0 = maximal
/// diversity), matching Mwmbl's `MMR_LAMBDA`.
pub const MMR_LAMBDA: f64 = 0.7;
/// Weight of same-domain similarity inside the similarity kernel (`0.8`
/// same-domain, `0.2` title/extract bag-of-words cosine in Mwmbl).
pub const DOMAIN_SIMILARITY_WEIGHT: f64 = 0.8;
/// Maximum number of top results diversified (`MMR_WINDOW` in Mwmbl).
pub const MMR_WINDOW: usize = 50;

fn normalized_bow(doc: &Doc) -> Vec<(String, f64)> {
    let text = format!("{} {}", doc.title, doc.meta_desc);
    if text.trim().is_empty() {
        return Vec::new();
    }
    let tokens = tokenize(&text);
    if tokens.is_empty() {
        return Vec::new();
    }
    let mut counts: Vec<(String, f64)> = Vec::new();
    for token in tokens {
        if let Some(entry) = counts.iter_mut().find(|(t, _)| *t == token) {
            entry.1 += 1.0;
        } else {
            counts.push((token, 1.0));
        }
    }
    let norm = counts
        .iter()
        .map(|(_, c)| c * c)
        .sum::<f64>()
        .sqrt()
        .max(1e-9);
    for (_, c) in counts.iter_mut() {
        *c /= norm;
    }
    counts
}

fn text_cosine(a: &[(String, f64)], b: &[(String, f64)]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let mut dot = 0.0;
    for (token, weight) in short {
        if let Some((_, other)) = long.iter().find(|(t, _)| t == token) {
            dot += weight * other;
        }
    }
    dot
}

fn host_key(domain: &str) -> String {
    domain.trim_start_matches("www.").to_lowercase()
}

/// Re-order a relevance-sorted hit list within the top `window` so
/// same-domain / near-duplicate results sink below fresher relevant ones,
/// without dropping any result. `hits` are `(doc_position, score)` pairs.
pub fn rerank(docs: &[Doc], hits: Vec<(usize, f64)>, window: usize) -> Vec<(usize, f64)> {
    let n = hits.len();
    if n <= 2 || window < 2 {
        return hits;
    }
    let window = window.min(MMR_WINDOW).min(n);
    let mut head: Vec<(usize, f64)> = hits[..window].to_vec();
    let tail: Vec<(usize, f64)> = hits[window..].to_vec();

    let relevance: Vec<f64> = (0..window)
        .map(|i| (window - i) as f64 / window as f64)
        .collect();
    let bows: Vec<Vec<(String, f64)>> = head
        .iter()
        .map(|(pos, _)| docs.get(*pos).map(normalized_bow).unwrap_or_default())
        .collect();
    let hosts: Vec<String> = head
        .iter()
        .map(|(pos, _)| {
            docs.get(*pos)
                .map(|d| host_key(&d.domain))
                .unwrap_or_default()
        })
        .collect();

    let mut remaining: Vec<usize> = (0..window).collect();
    let mut max_sim = vec![0.0f64; window];
    let mut selected: Vec<usize> = Vec::with_capacity(window);
    while !remaining.is_empty() {
        let mut best_idx = 0usize;
        let mut best_value = f64::NEG_INFINITY;
        for (ri, &i) in remaining.iter().enumerate() {
            let value = MMR_LAMBDA * relevance[i] - (1.0 - MMR_LAMBDA) * max_sim[i];
            if value > best_value {
                best_value = value;
                best_idx = ri;
            }
        }
        let best = remaining.remove(best_idx);
        selected.push(best);
        for &j in &remaining {
            let domain_sim = if !hosts[best].is_empty() && hosts[best] == hosts[j] {
                DOMAIN_SIMILARITY_WEIGHT
            } else {
                0.0
            };
            let sim = domain_sim + (1.0 - DOMAIN_SIMILARITY_WEIGHT) * text_cosine(&bows[best], &bows[j]);
            if sim > max_sim[j] {
                max_sim[j] = sim;
            }
        }
    }

    let mut out: Vec<(usize, f64)> = Vec::with_capacity(n);
    let mut head_opt: Vec<Option<(usize, f64)>> = head.drain(..).map(Some).collect();
    for i in selected {
        if let Some(item) = head_opt[i].take() {
            out.push(item);
        }
    }
    out.extend(tail);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(id: usize, domain: &str, title: &str, meta: &str) -> Doc {
        Doc {
            id,
            url: format!("https://{domain}/article-{id}"),
            domain: domain.into(),
            title: title.into(),
            meta_desc: meta.into(),
            headings: String::new(),
            body: String::new(),
            lang: "fa".into(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        }
    }

    #[test]
    fn demotes_same_domain_duplicate_below_different_domain() {
        let docs = vec![
            doc(0, "a.ir", "آموزش پایتون برای مبتدیان", "مقدمه‌ای بر زبان پایتون"),
            doc(1, "a.ir", "آموزش پایتون برای مبتدیان", "مقدمه‌ای بر زبان پایتون"),
            doc(2, "b.ir", "برنامه‌نویسی با پایتون", "راهنمای زبان پایتون"),
        ];
        // Relevance order: duplicate same-domain result at #2, diverse at #3.
        let hits = vec![(0, 10.0), (1, 9.0), (2, 5.0)];
        let out = rerank(&docs, hits, 50);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].0, 0);
        // The near-duplicate from the same domain is demoted after the
        // different-domain result, but still present.
        assert_eq!(out[1].0, 2);
        assert_eq!(out[2].0, 1);
    }

    #[test]
    fn short_lists_and_tail_keep_order() {
        let docs = vec![
            doc(0, "a.ir", "خبر اول", "متن"),
            doc(1, "b.ir", "خبر دوم", "متن"),
            doc(2, "c.ir", "خبر سوم", "متن"),
            doc(3, "d.ir", "خبر چهارم", "متن"),
        ];
        // <=2 hits untouched.
        let two = vec![(0, 2.0), (1, 1.0)];
        assert_eq!(rerank(&docs, two.clone(), 50), two);
        // Tail beyond the MMR window keeps relevance order.
        let many: Vec<(usize, f64)> = (0..4).map(|i| (i, 4.0 - i as f64)).collect();
        let out = rerank(&docs, many.clone(), 2);
        assert_eq!(out.len(), 4);
        assert_eq!(out[2], many[2]);
        assert_eq!(out[3], many[3]);
    }
}
