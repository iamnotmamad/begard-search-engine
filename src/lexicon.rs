//! Modular, file-backed bilingual lexicon + semantic expansion store.
//!
//! The curated synonym/translation table used to live as a hard-coded match
//! arm in `index.rs`. It now ships as `seeds/lexicon.json` and is loaded
//! from a runtime copy (`data/lexicon.json` by default, override with
//! `BEGARD_LEXICON_PATH`). The auto-lexicon (`translate.rs`) and the sorter
//! agent (`sorter.rs`) append newly discovered translations, synonyms,
//! related terms, short meanings and topic labels to the JSON file so the
//! word list grows without recompiling.

use crate::learn::LearnModel;
use crate::tokenizer::{is_stopword, normalize, tokenize};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const LEXICON_SEED: &str = include_str!("../seeds/lexicon.json");

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LexEntry {
    /// Other-language forms (fa <-> en) discovered from the seed, Google
    /// Translate, MyMemory or the sorter agent.
    #[serde(default)]
    pub translations: Vec<String>,
    /// Same-language equivalents / spelling variants.
    #[serde(default)]
    pub synonyms: Vec<String>,
    /// Softer semantic neighbours (not coverage-bearing on their own).
    #[serde(default)]
    pub related: Vec<String>,
    /// Short gloss / meaning (usually filled by the sorter agent).
    #[serde(default)]
    pub meaning: String,
    /// Topic bucket (e.g. فناوری / آموزش / سلامت / سفر ...).
    #[serde(default)]
    pub topic: String,
    /// Provenance: seed, google, mymemory, agent, corpus...
    #[serde(default)]
    pub source: String,
}

impl LexEntry {
    pub fn is_empty(&self) -> bool {
        self.translations.is_empty()
            && self.synonyms.is_empty()
            && self.related.is_empty()
            && self.meaning.is_empty()
            && self.topic.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lexicon {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub description: String,
    /// Canonical token -> entry (BTreeMap keeps the JSON deterministic).
    pub entries: BTreeMap<String, LexEntry>,
    #[serde(skip)]
    pub path: Option<PathBuf>,
    #[serde(skip)]
    dirty: bool,
}

fn default_version() -> u32 {
    1
}

impl Default for Lexicon {
    fn default() -> Self {
        Self {
            version: 1,
            description: String::new(),
            entries: BTreeMap::new(),
            path: None,
            dirty: false,
        }
    }
}

/// Canonical lookup key: NFKC/folding via `normalize`, lowercase, no ZWNJ.
/// Keeps multi-word surface phrases intact for the API but lookups of single
/// tokens use the same folding as the indexer.
pub fn canonical_key(raw: &str) -> String {
    let n = normalize(raw.trim());
    n.chars()
        .filter(|&c| c != '\u{200C}')
        .collect::<String>()
        .trim()
        .to_lowercase()
}

/// Does the string contain Persian/Arabic script letters?
pub fn has_persian(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{FB50}'..='\u{FDFF}'))
}

/// Default runtime JSON path. Writes next to the live corpus (`data/`).
pub fn default_runtime_path() -> PathBuf {
    if let Ok(p) = std::env::var("BEGARD_LEXICON_PATH") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    PathBuf::from("data/lexicon.json")
}

/// Reject machine-translation / scraper garbage before it enters the lexicon
/// or expands a query: markup fragments (`[cases/cases_List.xml?APP_TITLE]`),
/// URLs, code tokens, over-long phrases and punctuation-heavy output. One bad
/// MyMemory answer for «کار» used to make every page containing `app`/`case`
/// count as covering the query.
pub fn is_clean_lexeme(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() || t.chars().count() > 36 {
        return false;
    }
    let words = t.split_whitespace().count();
    if words > 4 {
        return false;
    }
    let low = t.to_lowercase();
    if ["http", "www.", ".com", ".ir", ".org", ".xml", ".json", ".html", "app_title", "cases_list"]
        .iter()
        .any(|bad| low.contains(bad))
    {
        return false;
    }
    t.chars().all(|c| {
        c.is_alphanumeric() || matches!(c, ' ' | '\u{200C}' | '-' | '\'' | '’' | '،' | ',')
    })
}

fn merge_strings(dst: &mut Vec<String>, src: &[String], skip_self: Option<&str>) -> bool {
    let mut changed = false;
    for raw in src {
        let item = raw.trim();
        if item.is_empty() || !is_clean_lexeme(item) {
            continue;
        }
        if let Some(s) = skip_self {
            if canonical_key(item) == s {
                continue;
            }
        }
        if !dst.iter().any(|x| canonical_key(x) == canonical_key(item)) {
            dst.push(item.to_string());
            changed = true;
        }
    }
    changed
}

impl LexEntry {
    pub fn merge_from(&mut self, other: &LexEntry) -> bool {
        let mut changed = false;
        changed |= merge_strings(&mut self.translations, &other.translations, None);
        changed |= merge_strings(&mut self.synonyms, &other.synonyms, None);
        changed |= merge_strings(&mut self.related, &other.related, None);
        if self.meaning.is_empty() && !other.meaning.is_empty() {
            self.meaning = other.meaning.clone();
            changed = true;
        }
        if self.topic.is_empty() && !other.topic.is_empty() {
            self.topic = other.topic.clone();
            changed = true;
        }
        if !other.source.is_empty() && !self.source.split('+').any(|s| s == other.source) {
            self.source = if self.source.is_empty() {
                other.source.clone()
            } else {
                format!("{}+{}", self.source, other.source)
            };
            changed = true;
        }
        changed
    }
}

impl Lexicon {
    pub fn from_json_str(text: &str) -> Result<Self, String> {
        let parsed: Lexicon = serde_json::from_str(text).map_err(|e| e.to_string())?;
        Ok(Self::normalized(parsed))
    }

    /// Canonicalize all keys and merge duplicate keys (e.g. `نرم‌افزار` and
    /// `نرمافزار` collapse to one entry).
    fn normalized(mut raw: Lexicon) -> Self {
        let mut out = BTreeMap::new();
        for (k, mut v) in std::mem::take(&mut raw.entries) {
            let ck = canonical_key(&k);
            if ck.is_empty() {
                continue;
            }
            // Remove self references and malformed machine translations.
            v.translations
                .retain(|x| canonical_key(x) != ck && is_clean_lexeme(x));
            v.synonyms
                .retain(|x| canonical_key(x) != ck && is_clean_lexeme(x));
            v.related
                .retain(|x| canonical_key(x) != ck && is_clean_lexeme(x));
            if !v.topic.is_empty() && !is_clean_lexeme(&v.topic) {
                v.topic.clear();
            }
            dedup_in_place(&mut v.translations);
            dedup_in_place(&mut v.synonyms);
            dedup_in_place(&mut v.related);
            out.entry(ck)
                .and_modify(|existing: &mut LexEntry| {
                    existing.merge_from(&v);
                })
                .or_insert(v);
        }
        raw.entries = out;
        raw
    }

    pub fn seed() -> Self {
        Self::from_json_str(LEXICON_SEED).unwrap_or_default()
    }

    pub fn load_from_file(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut lex = Self::from_json_str(&text)?;
        lex.path = Some(path.to_path_buf());
        Ok(lex)
    }

    /// Seed + runtime overlay. The seed guarantees baseline curated entries
    /// even if the runtime JSON is partial; the runtime file carries growth.
    pub fn load_runtime() -> Self {
        let mut lex = Self::seed();
        let path = default_runtime_path();
        lex.path = Some(path.clone());
        if let Ok(disk) = std::fs::read_to_string(&path) {
            if let Ok(mut rt) = Self::from_json_str(&disk) {
                for (k, v) in std::mem::take(&mut rt.entries) {
                    lex.entries
                        .entry(k)
                        .and_modify(|e| {
                            e.merge_from(&v);
                        })
                        .or_insert(v);
                }
                lex.path = Some(path);
            }
        }
        lex.dirty = false;
        lex
    }

    pub fn save(&mut self) -> Result<(), String> {
        let path = self.path.clone().unwrap_or_else(default_runtime_path);
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
        self.path = Some(path);
        self.dirty = false;
        Ok(())
    }

    pub fn save_if_dirty(&mut self) -> Result<bool, String> {
        if self.dirty {
            self.save()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, term: &str) -> Option<&LexEntry> {
        let k = canonical_key(term);
        self.entries.get(&k)
    }

    /// All same-language synonyms + cross-language translations for a token.
    /// This is the replacement for the old hard-coded `match term` table.
    pub fn expansions(&self, term: &str) -> Vec<String> {
        let Some(e) = self.get(term) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for x in e.synonyms.iter().chain(e.translations.iter()) {
            if !is_clean_lexeme(x) {
                continue;
            }
            if !out.iter().any(|y: &String| canonical_key(y) == canonical_key(x)) {
                out.push(x.clone());
            }
        }
        out
    }

    /// Backwards-compatible alias used by older call sites/tests.
    pub fn synonyms(&self, term: &str) -> Vec<String> {
        self.expansions(term)
    }

    pub fn related(&self, term: &str) -> Vec<String> {
        self.get(term)
            .map(|e| {
                e.related
                    .iter()
                    .filter(|x| is_clean_lexeme(x))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Merge one entry under `term`. Returns true when something changed.
    pub fn merge_entry(&mut self, term: &str, entry: &LexEntry) -> bool {
        let key = canonical_key(term);
        if key.is_empty() || entry.is_empty() {
            return false;
        }
        // Strip self references and malformed machine translations before merging.
        let mut clean = entry.clone();
        clean
            .translations
            .retain(|x| is_clean_lexeme(x) && canonical_key(x) != key);
        clean
            .synonyms
            .retain(|x| is_clean_lexeme(x) && canonical_key(x) != key);
        clean
            .related
            .retain(|x| is_clean_lexeme(x) && canonical_key(x) != key);
        let changed = match self.entries.get_mut(&key) {
            Some(existing) => existing.merge_from(&clean),
            None => {
                self.entries.insert(key, clean);
                true
            }
        };
        if changed {
            self.dirty = true;
        }
        changed
    }

    /// Record an automatic translation and (for single/short translated
    /// forms) a reverse link, so both «دانشگاه» → «university» and
    /// «university» → «دانشگاه» become searchable variants.
    pub fn note_translation(&mut self, word: &str, translated: &str, provider: &str) -> bool {
        let word = word.trim();
        let translated = translated.trim();
        if !is_clean_lexeme(translated) {
            return false;
        }
        if word.is_empty() || translated.is_empty() || canonical_key(word) == canonical_key(translated) {
            return false;
        }
        let mut changed = false;
        let src_lang_fa = has_persian(word);
        let dst_lang_fa = has_persian(translated);

        let mut entry = LexEntry {
            source: provider.to_string(),
            ..Default::default()
        };
        // Same-script result is a synonym; cross-script is a translation.
        if src_lang_fa == dst_lang_fa {
            entry.synonyms.push(translated.to_string());
        } else {
            entry.translations.push(translated.to_string());
        }
        changed |= self.merge_entry(word, &entry);

        // Reverse link for single words / ZWNJ compounds. Multi-word phrase
        // results are kept on the source entry and split at query expansion
        // time by `Index` instead of becoming a noisy phrase key.
        if translated.split_whitespace().count() == 1 && word.split_whitespace().count() == 1 {
            if let Some(part) = tokenize(translated).into_iter().next() {
                let mut rev = LexEntry {
                    source: provider.to_string(),
                    ..Default::default()
                };
                // Reverse of synonym/translation is the same relation.
                if src_lang_fa == dst_lang_fa {
                    rev.synonyms.push(word.to_string());
                } else {
                    rev.translations.push(word.to_string());
                }
                changed |= self.merge_entry(&part, &rev);
            }
        }
        changed
    }

    /// Merge an agent-enriched entry (translations/synonyms/related/meaning/topic).
    pub fn note_agent_entry(&mut self, term: &str, entry: &LexEntry) -> bool {
        let mut e = entry.clone();
        let key = canonical_key(term);
        // Cross-script translations vs same-script synonyms are already
        // labelled by the agent prompt; if it only filled translations we
        // keep that as-is. Record the agent provenance.
        if !e.source.contains("agent") {
            e.source = if e.source.is_empty() {
                "agent".to_string()
            } else {
                format!("agent+{}", e.source)
            };
        }
        if canonical_key(term) != key {
            return self.merge_entry(&key, &e);
        }
        self.merge_entry(term, &e)
    }

    /// High-value corpus tokens not yet covered by the lexicon: frequent
    /// content words, Persian first, skipping stopwords/numbers/URLs/very
    /// short tokens. Used by the background auto-lexicon / sorter loop.
    pub fn unknown_terms(&self, learned: &LearnModel, existing_docs: Option<&[crate::index::Doc]>, limit: usize) -> Vec<String> {
        let mut scored: Vec<(String, f64)> = Vec::new();
        if let Some(docs) = existing_docs {
            // Prefer words seen in titles/headings/meta — they are topical.
            let mut title_tf: BTreeMap<String, f64> = BTreeMap::new();
            for d in docs {
                for t in tokenize(&format!("{} {} {}", d.title, d.headings, d.meta_desc)) {
                    *title_tf.entry(t).or_insert(0.0) += 1.0;
                }
            }
            for (tok, cf) in title_tf {
                if self.is_candidate(&tok) {
                    let df = learned.vocab.get(&tok).map(|x| x.0).unwrap_or(0) as f64;
                    let score = cf * 2.0 + df;
                    scored.push((tok, score));
                } else if tok.split_whitespace().count() > 1 {
                    // should not happen after tokenize, kept defensively
                    let _ = cf;
                }
            }
        }
        if scored.len() < limit {
            for (tok, (df, cf)) in &learned.vocab {
                if self.is_candidate(tok) {
                    scored.push((tok.clone(), (*cf as f64) * 0.1 + (*df as f64)));
                }
            }
        }
        scored.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        // Prioritize Persian words (the primary UI language), then other langs.
        for persian_pass in [true, false] {
            for (tok, _) in &scored {
                if out.len() >= limit {
                    break;
                }
                if has_persian(tok) != persian_pass {
                    continue;
                }
                if seen.insert(tok.clone()) {
                    out.push(tok.clone());
                }
            }
        }
        out
    }

    fn is_candidate(&self, tok: &str) -> bool {
        let chars = tok.chars().count();
        if chars < 3 || chars > 32 {
            return false;
        }
        if is_stopword(tok) || self.get(tok).is_some() {
            return false;
        }
        if tok.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        if tok.starts_with("http") || tok.contains('@') || tok.contains('/') {
            return false;
        }
        // Require at least one letter (Persian or Latin).
        tok.chars().any(|c| c.is_alphabetic())
    }

    pub fn stats(&self) -> serde_json::Value {
        let entries = self.len();
        let mut translations = 0usize;
        let mut synonyms = 0usize;
        let mut related = 0usize;
        let mut meanings = 0usize;
        let mut sourced_auto = 0usize;
        let mut topics: BTreeMap<String, usize> = BTreeMap::new();
        for e in self.entries.values() {
            translations += e.translations.len();
            synonyms += e.synonyms.len();
            related += e.related.len();
            if !e.meaning.is_empty() {
                meanings += 1;
            }
            if e.source != "seed" {
                sourced_auto += 1;
            }
            if !e.topic.is_empty() {
                *topics.entry(e.topic.clone()).or_insert(0) += 1;
            }
        }
        serde_json::json!({
            "path": self.path.as_ref().map(|p| p.display().to_string()),
            "entries": entries,
            "translations": translations,
            "synonyms": synonyms,
            "related": related,
            "meanings": meanings,
            "auto_grown_entries": sourced_auto,
            "topics": topics,
        })
    }
}

fn dedup_in_place(v: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    v.retain(|x| {
        let k = canonical_key(x);
        if k.is_empty() {
            false
        } else {
            seen.insert(k)
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_lexicon_loads_and_canonicalizes_zwnj() {
        let lex = Lexicon::seed();
        assert!(lex.len() > 100, "seed should carry the curated table");
        // ZWNJ-insensitive lookup: نرم‌افزار == نرمافزار.
        assert!(lex.synonyms("نرم‌افزار").iter().any(|s| s == "نرم‌افزار") || lex.get("نرم‌افزار").is_some());
        assert!(lex.expansions("موبایل").iter().any(|s| s == "phone"));
        assert!(lex.expansions("phone").iter().any(|s| s == "موبایل"));
        assert!(lex.expansions("دانشگاه").iter().any(|s| s == "university"));
        assert!(lex.expansions("university").iter().any(|s| s == "دانشگاه"));
        assert!(lex.related("موبایل").is_empty());
    }

    #[test]
    fn growth_merges_translations_reverse_links_and_persists() {
        let path = std::env::temp_dir().join(format!(
            "begard-lexicon-test-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let mut lex = Lexicon::seed();
        lex.path = Some(path.clone());
        assert!(lex.note_translation("دانشگاه", "university", "google"));
        assert!(lex.expansions("دانشگاه").iter().any(|s| s == "university"));
        // Reverse link created automatically.
        assert!(lex.expansions("university").iter().any(|s| s == "دانشگاه"));

        let entry = LexEntry {
            translations: vec!["شهید بهشتی".into()],
            synonyms: vec!["بهشتی".into()],
            related: vec!["دانشجو".into()],
            meaning: "نام دانشگاه".into(),
            topic: "آموزش".into(),
            source: "agent".into(),
        };
        assert!(lex.note_agent_entry("س بی یو", &entry));
        assert_eq!(lex.get("س بی یو").unwrap().topic, "آموزش");
        // No-op merge of the same data stays clean.
        assert!(!lex.note_agent_entry("س بی یو", &entry));

        lex.save().unwrap();
        let loaded = Lexicon::load_from_file(&path).unwrap();
        assert!(loaded.expansions("دانشگاه").iter().any(|s| s == "university"));
        assert_eq!(loaded.get("س بی یو").unwrap().meaning, "نام دانشگاه");
        // Seed entries are merged into a runtime file that lacks them.
        let partial = r#"{"version":1,"entries":{"شبکه":{"translations":["network"],"source":"google"}}}"#;
        std::fs::write(&path, partial).unwrap();
        let mut runtime = Lexicon::seed();
        runtime.path = Some(path.clone());
        if let Ok(disk) = Lexicon::load_from_file(&path) {
            for (k, v) in disk.entries {
                runtime.entries.entry(k).and_modify(|e| { e.merge_from(&v); }).or_insert(v);
            }
        }
        assert!(runtime.expansions("موبایل").iter().any(|s| s == "phone"));
        assert!(runtime.expansions("شبکه").iter().any(|s| s == "network"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn script_detection_and_entry_stats() {
        assert!(has_persian("دانشگاه"));
        assert!(!has_persian("university"));
        let mut lex = Lexicon::seed();
        let before = lex.len();
        lex.note_translation("کوانتوم", "quantum", "google");
        assert!(lex.len() >= before);
        let stats = lex.stats();
        assert!(stats["translations"].as_u64().unwrap() > 0);
        assert!(stats["topics"]["فناوری"].as_u64().unwrap() > 0);
    }
}
