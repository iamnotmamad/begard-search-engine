//! Automatic site-topic profiles (no hard-coded domain list).
//!
//! Groups the corpus by registrable-ish domain, scores topic labels from the
//! growing lexicon (plus lexical keyword fallback), and stores the result in
//! `<data>/topics.json`. The sorter agent can enrich a profile with a short
//! summary / cleaner topic labels; the offline builder works without AI.

use crate::index::Doc;
use crate::lexicon::{canonical_key, Lexicon};
use crate::tokenizer::{is_stopword, tokenize};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SiteTopicProfile {
    pub domain: String,
    pub pages: usize,
    /// Topic label with score (raw weighted evidence), highest first.
    pub topics: Vec<(String, f64)>,
    /// Distinctive title/heading keywords.
    pub keywords: Vec<String>,
    #[serde(default)]
    pub latest_published_at: String,
    /// Optional short summary written by the sorter agent.
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TopicsStore {
    pub generated_at: u64,
    pub sites: BTreeMap<String, SiteTopicProfile>,
}

impl TopicsStore {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn for_domain(&self, domain: &str) -> Option<&SiteTopicProfile> {
        let d = domain.trim().trim_start_matches("www.").to_lowercase();
        self.sites.get(&d)
    }
}

pub fn topics_path(data_dir: &Path) -> PathBuf {
    data_dir.join("topics.json")
}

fn now_ts() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn domain_key(domain: &str) -> String {
    domain
        .trim()
        .trim_start_matches("www.")
        .to_lowercase()
}

/// Build site profiles from the current corpus and lexicon. Lexicon topic
/// labels get weighted evidence from all occurrences of a term in a domain's
/// pages (title/headings/meta weighted 3x); distinctive title keywords fill
/// the rest. Deterministic and network-free.
pub fn build_site_topics(docs: &[Doc], lexicon: &Lexicon) -> TopicsStore {
    let mut by_domain: BTreeMap<String, Vec<&Doc>> = BTreeMap::new();
    let mut token_domains: HashMap<String, HashSet<String>> = HashMap::new();
    for d in docs {
        let dom = domain_key(&d.domain);
        if dom.is_empty() {
            continue;
        }
        by_domain.entry(dom.clone()).or_default().push(d);
        for tok in tokenize(&format!("{} {}", d.title, d.headings)) {
            if tok.chars().count() >= 3 && !is_stopword(&tok) {
                token_domains.entry(tok).or_default().insert(dom.clone());
            }
        }
    }
    let total_domains = by_domain.len().max(1) as f64;
    let mut sites = BTreeMap::new();
    for (dom, pages) in by_domain {
        let mut topic_scores: HashMap<String, f64> = HashMap::new();
        let mut kw_scores: HashMap<String, f64> = HashMap::new();
        let mut latest = String::new();
        for d in &pages {
            if !d.published_at.is_empty()
                && (latest.is_empty() || d.published_at > latest)
            {
                latest = d.published_at.clone();
            }
            let primary = tokenize(&format!("{} {}", d.title, d.headings));
            let meta = tokenize(&d.meta_desc);
            let body = tokenize(&d.body);
            for (toks, weight) in [(&primary, 3.0_f64), (&meta, 2.0), (&body, 1.0)] {
                for tok in toks {
                    if let Some(entry) = lexicon.get(tok) {
                        if !entry.topic.is_empty() {
                            *topic_scores.entry(entry.topic.clone()).or_insert(0.0) += weight;
                        }
                    }
                }
            }
            for tok in &primary {
                let count = tok.chars().count();
                if count < 3 || count > 30 || is_stopword(tok) || tok.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                if tok.chars().any(|c| c.is_ascii_digit()) {
                    continue;
                }
                let df_domains = token_domains.get(tok).map(|s| s.len()).unwrap_or(1) as f64;
                let idf = ((total_domains + 1.0) / (df_domains + 0.5)).ln().max(0.1);
                *kw_scores.entry(tok.clone()).or_insert(0.0) += 3.0 * idf;
            }
        }
        let mut topics: Vec<(String, f64)> = topic_scores.into_iter().collect();
        topics.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        topics.truncate(5);
        let mut keywords: Vec<(String, f64)> = kw_scores.into_iter().collect();
        keywords.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        let keywords = keywords.into_iter().take(10).map(|(k, _)| k).collect();
        sites.insert(
            dom.clone(),
            SiteTopicProfile {
                domain: dom,
                pages: pages.len(),
                topics,
                keywords,
                latest_published_at: latest,
                summary: String::new(),
                source: "auto".into(),
                updated_at: now_ts(),
            },
        );
    }
    TopicsStore {
        generated_at: now_ts(),
        sites,
    }
}

/// Merge rebuilt deterministic profiles with any agent-written summaries so
/// background rebuilds never throw away sorter enrichment.
pub fn merge_profiles(fresh: TopicsStore, previous: &TopicsStore) -> TopicsStore {
    let mut out = fresh;
    for (dom, prof) in out.sites.iter_mut() {
        if let Some(old) = previous.sites.get(dom) {
            if prof.summary.is_empty() && !old.summary.is_empty() {
                prof.summary = old.summary.clone();
            }
            if !old.source.contains("auto") && old.source.contains("agent") {
                prof.source = old.source.clone();
            }
        }
    }
    out
}

/// Merge an agent-enriched profile into the store (keeps deterministic
/// keywords if the agent returned none).
pub fn apply_agent_site(store: &mut TopicsStore, mut enriched: SiteTopicProfile) {
    let dom = domain_key(&enriched.domain);
    if dom.is_empty() {
        return;
    }
    enriched.domain = dom.clone();
    enriched.updated_at = now_ts();
    match store.sites.get_mut(&dom) {
        Some(existing) => {
            if !enriched.summary.is_empty() {
                existing.summary = enriched.summary.clone();
            }
            if !enriched.topics.is_empty() {
                existing.topics = enriched.topics.clone();
            }
            if !enriched.keywords.is_empty() {
                existing.keywords = enriched.keywords.clone();
            }
            if !enriched.source.is_empty() {
                existing.source = if existing.source.contains("agent") {
                    existing.source.clone()
                } else {
                    format!("auto+{}", enriched.source)
                };
            } else {
                existing.source = "auto+agent".into();
            }
            existing.updated_at = enriched.updated_at;
        }
        None => {
            store.sites.insert(dom, enriched);
        }
    }
}

/// Helper used by the sorter agent bridge: convert labels to scored topic
/// entries (equal confidence) and keep only unique non-empty labels.
pub fn labels_to_topics(labels: &[String]) -> Vec<(String, f64)> {
    let mut seen = HashSet::new();
    labels
        .iter()
        .filter_map(|l| {
            let l = l.trim();
            if l.is_empty() {
                return None;
            }
            let key = canonical_key(l);
            if seen.insert(key) {
                Some((l.to_string(), 1.0))
            } else {
                None
            }
        })
        .take(6)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(id: usize, domain: &str, title: &str, body: &str) -> Doc {
        Doc {
            id,
            url: format!("https://{domain}/"),
            domain: domain.to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".into(),
            published_at: if id == 0 { "2026-12-01" } else { "" }.into(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        }
    }

    #[test]
    fn site_topics_inferred_from_lexicon_and_keywords() {
        let lex = Lexicon::seed();
        let docs = vec![
            mk(0, "digiato.com", "دانشگاه و موبایل", "دانشگاه شهید بهشتی گوشی موبایل"),
            mk(1, "news.example.ir", "دانشگاه علوم پزشکی", "دانشگاه بیمارستان پزشک"),
            mk(2, "www.digiato.com", "خودرو جدید", "قیمت خودرو و ماشین"),
        ];
        let store = build_site_topics(&docs, &lex);
        let d = store.for_domain("digiato.com").unwrap();
        assert_eq!(d.pages, 2);
        assert!(!d.topics.is_empty());
        assert!(d.keywords.iter().any(|k| k == "دانشگاه" || k == "موبایل" || k == "خودرو"));
        let n = store.for_domain("www.news.example.ir").unwrap();
        assert!(n.topics.iter().any(|(t, _)| t == "آموزش" || t == "سلامت"));
        assert_eq!(n.latest_published_at, "");
    }

    #[test]
    fn merge_preserves_agent_summary_and_apply_agent_site() {
        let lex = Lexicon::seed();
        let docs = vec![mk(0, "digiato.com", "دانشگاه", "موبایل")];
        let mut store = build_site_topics(&docs, &lex);
        apply_agent_site(
            &mut store,
            SiteTopicProfile {
                domain: "www.digiato.com".into(),
                topics: vec![("فناوری".into(), 1.0)],
                keywords: vec!["فناوری".into()],
                summary: "رسانه فناوری".into(),
                source: "agent".into(),
                ..Default::default()
            },
        );
        let d = store.for_domain("digiato.com").unwrap();
        assert_eq!(d.summary, "رسانه فناوری");
        assert!(d.source.contains("agent"));
        let fresh = build_site_topics(&docs, &lex);
        let merged = merge_profiles(fresh, &store);
        assert_eq!(merged.for_domain("digiato.com").unwrap().summary, "رسانه فناوری");
        assert!(labels_to_topics(&["فناوری".into(), "فناوری".into(), "".into()]).len() == 1);
    }

    #[test]
    fn store_roundtrip_json() {
        let path = std::env::temp_dir().join(format!("begard-topics-test-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let lex = Lexicon::seed();
        let docs = vec![mk(0, "digiato.com", "موبایل", "دانشگاه")];
        let store = build_site_topics(&docs, &lex);
        store.save(&path).unwrap();
        let loaded = TopicsStore::load(&path);
        assert_eq!(loaded.for_domain("digiato.com").unwrap().pages, 1);
        let _ = std::fs::remove_file(&path);
    }
}
