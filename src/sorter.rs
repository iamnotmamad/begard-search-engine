//! Sorter AI agent — OpenAI-compatible enrichment worker.
//!
//! Config comes from `.env` / environment (`config.rs`): default API type
//! `openai`, base URL `http://localhost:20128/v1`, model
//! `oc/deepseek-v4.1-flash-free`, provider `oc`.
//!
//! The agent receives batches of unknown corpus words and returns structured
//! translations/synonyms/related terms/short meanings/topics. It can also
//! summarize a site's topic profile. When the endpoint is unavailable the
//! pipeline degrades gracefully to the keyless translation backends
//! (`translate.rs`), so the lexicon still grows.

use crate::config::SorterConfig;
use crate::lexicon::{canonical_key, LexEntry, Lexicon};
use crate::translate;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Rich word entry returned by the sorter agent.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AgentWord {
    #[serde(default)]
    pub term: String,
    #[serde(default)]
    pub translations: Vec<String>,
    #[serde(default)]
    pub synonyms: Vec<String>,
    #[serde(default)]
    pub related: Vec<String>,
    #[serde(default)]
    pub meaning: String,
    #[serde(default)]
    pub topic: String,
}

impl AgentWord {
    pub fn to_lex_entry(&self) -> LexEntry {
        LexEntry {
            translations: self.translations.clone(),
            synonyms: self.synonyms.clone(),
            related: self.related.clone(),
            meaning: self.meaning.clone(),
            topic: self.topic.clone(),
            source: "agent".into(),
        }
    }
}

/// Site profile enrichment returned by the sorter agent.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AgentSite {
    #[serde(default)]
    pub domain: String,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WordCycleReport {
    pub requested: usize,
    pub agent_entries: usize,
    pub agent_error: Option<String>,
    pub translated: usize,
    pub added: usize,
    pub errors: Vec<String>,
    pub words: Vec<AgentWord>,
}

pub struct SorterAgent {
    pub config: SorterConfig,
    client: reqwest::Client,
}

impl SorterAgent {
    pub fn new(config: SorterConfig) -> Self {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(config.timeout_secs.max(5)))
            .connect_timeout(std::time::Duration::from_secs(5))
            .user_agent("BegardSorterAgent/1.0")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { config, client }
    }

    /// True when a real chat completion call can be made.
    pub fn enabled(&self) -> bool {
        self.config.enabled && self.config.api_type == "openai"
    }

    pub async fn chat_json(&self, system: &str, user: &str) -> Result<Value, String> {
        if !self.enabled() {
            return Err("sorter agent disabled or unsupported api_type".into());
        }
        let mut req = self
            .client
            .post(self.config.chat_completions_url())
            .json(&json!({
                "model": self.config.model,
                "messages": [
                    {"role": "system", "content": system},
                    {"role": "user", "content": user}
                ],
                "temperature": 0.1,
                "stream": false
            }));
        if !self.config.api_key.is_empty() {
            req = req.bearer_auth(&self.config.api_key);
        }
        if !self.config.provider.is_empty() {
            // Harmless custom header understood by some local routers.
            req = req.header("X-Provider", &self.config.provider);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("sorter agent request failed: {e}"))?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "sorter agent HTTP {}: {}",
                status.as_u16(),
                body.chars().take(200).collect::<String>()
            ));
        }
        let v: Value = serde_json::from_str(&body)
            .map_err(|e| format!("sorter agent invalid JSON response: {e}"))?;
        let msg = v
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .ok_or_else(|| "sorter agent response missing choices[0].message".to_string())?;
        let content = message_content(msg);
        if content.trim().is_empty() {
            return Err("sorter agent returned empty content".into());
        }
        extract_json_value(&content)
    }

    /// Ask the agent for structured enrichment of a batch of words.
    pub async fn enrich_words(&self, words: &[String]) -> Result<Vec<AgentWord>, String> {
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let system = "You are Begard Sorter, a Persian-first multilingual search lexicon editor. \
Return ONLY strict JSON, no markdown or commentary.";
        let list = words
            .iter()
            .map(|w| format!("- {w}"))
            .collect::<Vec<_>>()
            .join("\n");
        let user = format!(
            "For each word below return its cross-language translation(s), same-language synonyms, \
semantic related terms, a very short meaning/gloss in Persian (meaning), and one topic label in Persian \
(one of: فناوری، آموزش، سلامت، سفر، شغل، سرگرمی، خودرو، خرید، اخبار، ورزش، فرهنگ، عمومی). \
Keep translations in the opposite language (Persian<->English) and synonyms in the same language. \
Do NOT invent words that are not related. Max 6 items per list. \
Return JSON exactly like: {{\"words\":[{{\"term\":\"...\",\"translations\":[\"...\"],\"synonyms\":[\"...\"],\"related\":[\"...\"],\"meaning\":\"...\",\"topic\":\"...\"}}]}}.\n\nWords:\n{list}"
        );
        let v = self.chat_json(system, &user).await?;
        let items = if let Some(arr) = v.get("words").and_then(|w| w.as_array()) {
            arr.clone()
        } else if let Some(arr) = v.as_array() {
            arr.clone()
        } else {
            return Err("sorter agent JSON did not contain a words array".into());
        };
        let mut out: Vec<AgentWord> = Vec::new();
        for item in items {
            let Ok(mut w) = serde_json::from_value::<AgentWord>(item) else {
                continue;
            };
            w.term = w.term.trim().to_string();
            if w.term.is_empty() {
                continue;
            }
            // Only keep terms we actually asked for (prevents hallucinated keys).
            if !words.iter().any(|x| canonical_key(x) == canonical_key(&w.term)) {
                continue;
            }
            sanitize_word(&mut w);
            if w.translations.is_empty()
                && w.synonyms.is_empty()
                && w.related.is_empty()
                && w.meaning.is_empty()
                && w.topic.is_empty()
            {
                continue;
            }
            out.push(w);
        }
        Ok(out)
    }

    /// Ask the agent to classify/summarize one site from a small title sample.
    pub async fn enrich_site(
        &self,
        domain: &str,
        titles: &[String],
        keywords: &[String],
    ) -> Result<AgentSite, String> {
        let system = "You are Begard Sorter, a Persian-first multilingual site classifier. \
Return ONLY strict JSON, no markdown.";
        let title_lines = titles
            .iter()
            .take(12)
            .map(|t| format!("- {}", t.chars().take(140).collect::<String>()))
            .collect::<Vec<_>>()
            .join("\n");
        let user = format!(
            "Classify this website in Persian. Domain: {domain}\nTitles:\n{title_lines}\nSample keywords: {}\n\
Return JSON exactly like: {{\"domain\":\"{domain}\",\"topics\":[\"موضوع۱\",\"موضوع۲\"],\"keywords\":[\"کلیدواژه\"],\"summary\":\"یک جمله کوتاه فارسی\"}}. Max 3 topics, 8 keywords, summary <= 160 chars.",
            keywords.join(", ")
        );
        let v = self.chat_json(system, &user).await?;
        let mut site: AgentSite = serde_json::from_value(v)
            .map_err(|e| format!("sorter agent site JSON invalid: {e}"))?;
        if site.domain.trim().is_empty() {
            site.domain = domain.to_string();
        }
        site.topics = clean_list(&site.topics, 3, 40);
        site.keywords = clean_list(&site.keywords, 8, 40);
        site.summary = site.summary.trim().chars().take(300).collect();
        Ok(site)
    }

    /// Complete enrichment cycle for a batch of words:
    /// 1) call the sorter agent when enabled (rich entries),
    /// 2) fill any missing translations with Google/MyMemory (if auto_lexicon),
    /// 3) merge everything into the lexicon (dirty flag set; caller saves).
    pub async fn grow_words_cycle(
        &self,
        lexicon: &mut Lexicon,
        words: &[String],
        translate_client: &reqwest::Client,
    ) -> WordCycleReport {
        let mut report = WordCycleReport {
            requested: words.len(),
            ..Default::default()
        };
        if words.is_empty() {
            return report;
        }
        if self.enabled() {
            match self.enrich_words(words).await {
                Ok(entries) => {
                    report.agent_entries = entries.len();
                    for w in &entries {
                        let entry = w.to_lex_entry();
                        // Merge both directions for each translation.
                        for t in &w.translations {
                            if lexicon.note_translation(&w.term, t, "agent") {
                                report.added += 1;
                            }
                        }
                        if lexicon.note_agent_entry(&w.term, &entry) {
                            report.added += 1;
                        }
                    }
                    report.words = entries;
                }
                Err(e) => {
                    report.agent_error = Some(e.clone());
                    report.errors.push(e);
                }
            }
        }
        if self.config.auto_lexicon {
            for word in words {
                let has_translation = lexicon
                    .get(word)
                    .map(|e| !e.translations.is_empty())
                    .unwrap_or(false);
                if has_translation {
                    continue;
                }
                let res = translate::grow_word(
                    translate_client,
                    lexicon,
                    word,
                    &self.config.translate_providers,
                )
                .await;
                if res.added {
                    report.translated += 1;
                    report.added += 1;
                }
                if let Some(err) = res.error {
                    // Keep errors bounded; individual provider misses are common.
                    if report.errors.len() < 8 {
                        report.errors.push(format!("{word}: {err}"));
                    }
                }
                if report.words.iter().any(|w| canonical_key(&w.term) == canonical_key(word)) {
                    continue;
                }
                if let Some(e) = lexicon.get(word) {
                    report.words.push(AgentWord {
                        term: word.clone(),
                        translations: e.translations.clone(),
                        synonyms: e.synonyms.clone(),
                        related: e.related.clone(),
                        meaning: e.meaning.clone(),
                        topic: e.topic.clone(),
                    });
                }
            }
        }
        report
    }
}

pub(crate) fn message_content(msg: &Value) -> String {
    if let Some(s) = msg.get("content").and_then(|c| c.as_str()) {
        return s.to_string();
    }
    if let Some(arr) = msg.get("content").and_then(|c| c.as_array()) {
        let mut out = String::new();
        for part in arr {
            if let Some(t) = part.get("text").and_then(|x| x.as_str()) {
                out.push_str(t);
            } else if let Some(t) = part.as_str() {
                out.push_str(t);
            }
        }
        return out;
    }
    // Some reasoning models expose the payload in reasoning_content.
    msg.get("reasoning_content")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string()
}

/// Extract a JSON object/array from an LLM reply that may be wrapped in
/// code fences or contain surrounding prose.
pub fn extract_json_value(content: &str) -> Result<Value, String> {
    let trimmed = content.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return Ok(v);
    }
    // Strip fenced block if present.
    let mut candidate = trimmed;
    if let Some(start) = trimmed.find("```") {
        let after = &trimmed[start + 3..];
        let after = after.strip_prefix("json").unwrap_or(after);
        let after = after.trim_start();
        if let Some(end) = after.rfind("```") {
            candidate = &after[..end];
        }
    }
    if let Ok(v) = serde_json::from_str::<Value>(candidate.trim()) {
        return Ok(v);
    }
    // Last resort: slice from first `{`/`[` to matching last `}`/`]`.
    let obj_start = candidate.find('{');
    let arr_start = candidate.find('[');
    let (start, close) = match (obj_start, arr_start) {
        (Some(o), Some(a)) if a < o => (a, ']'),
        (Some(o), _) => (o, '}'),
        (None, Some(a)) => (a, ']'),
        _ => return Err("no JSON found in sorter agent response".into()),
    };
    let slice = &candidate[start..];
    let end = slice.rfind(close).ok_or("unterminated JSON in sorter response")?;
    serde_json::from_str::<Value>(&slice[..=end])
        .map_err(|e| format!("sorter agent JSON parse failed: {e}"))
}

fn sanitize_word(w: &mut AgentWord) {
    w.translations = clean_list(&w.translations, 8, 60);
    w.synonyms = clean_list(&w.synonyms, 8, 60);
    w.related = clean_list(&w.related, 8, 60);
    w.meaning = w.meaning.trim().chars().take(240).collect();
    w.topic = w.topic.trim().chars().take(40).collect();
}

fn clean_list(items: &[String], max_items: usize, max_chars: usize) -> Vec<String> {
    let mut out = Vec::new();
    for raw in items {
        let s = raw.trim();
        if s.is_empty() || s.chars().count() > max_chars {
            continue;
        }
        if !out.iter().any(|x: &String| canonical_key(x) == canonical_key(s)) {
            out.push(s.to_string());
        }
        if out.len() >= max_items {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_extraction_handles_fences_and_prose() {
        let fenced = "Here you go:\n```json\n{\"words\":[{\"term\":\"کوانتوم\"}]}\n```\nDone.";
        let v = extract_json_value(fenced).unwrap();
        assert_eq!(v["words"][0]["term"], "کوانتوم");
        let plain = "{\"ok\":true}";
        assert_eq!(extract_json_value(plain).unwrap()["ok"], true);
        assert!(extract_json_value("no json here").is_err());
    }

    #[test]
    fn agent_word_sanitizes_and_maps_to_lexicon_entry() {
        let mut w = AgentWord {
            term: " کوانتوم ".into(),
            translations: vec!["quantum".into(), " quantum ".into(), "".into()],
            synonyms: vec!["فیزیک کوانتومی".into()],
            related: vec!["اتم".into(), "ذره".into()],
            meaning: "  علم بررسی ذرات بنیادی  ".into(),
            topic: " فناوری ".into(),
        };
        sanitize_word(&mut w);
        assert_eq!(w.translations, vec!["quantum"]);
        assert_eq!(w.synonyms, vec!["فیزیک کوانتومی"]);
        assert_eq!(w.meaning, "علم بررسی ذرات بنیادی");
        assert_eq!(w.topic, "فناوری");
        let entry = w.to_lex_entry();
        assert_eq!(entry.source, "agent");
        assert!(entry.translations.contains(&"quantum".to_string()));
    }

    #[test]
    fn chat_content_parser_handles_string_and_parts() {
        let m = json!({"content":"hello"});
        assert_eq!(message_content(&m), "hello");
        let m2 = json!({"content":[{"type":"text","text":"hi "},{"type":"text","text":"there"}]});
        assert_eq!(message_content(&m2), "hi there");
        let m3 = json!({"content":null,"reasoning_content":"{\"a\":1}"});
        assert_eq!(message_content(&m3), "{\"a\":1}");
    }

    #[test]
    fn disabled_agent_degrades_to_translation_pipeline() {
        let mut cfg = SorterConfig::default();
        cfg.enabled = false;
        cfg.auto_lexicon = false;
        let agent = SorterAgent::new(cfg);
        assert!(!agent.enabled());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut lex = Lexicon::seed();
        let before = lex.len();
        let client = reqwest::Client::new();
        let report = rt.block_on(agent.grow_words_cycle(&mut lex, &["x".to_string()], &client));
        assert_eq!(report.requested, 1);
        assert_eq!(lex.len(), before);
        assert!(report.agent_error.is_none());
    }

    #[test]
    fn agent_site_parse_cleans_lists() {
        let site: AgentSite = serde_json::from_value(json!({
            "domain": "digiato.com",
            "topics": ["فناوری", "فناوری", "اخبار", "خودرو", "اضافه"],
            "keywords": ["موبایل", "گوشی"],
            "summary": "رسانه خبری فناوری"
        }))
        .unwrap();
        let mut s = site;
        s.topics = clean_list(&s.topics, 3, 40);
        assert_eq!(s.topics, vec!["فناوری", "اخبار", "خودرو"]);
    }
}
