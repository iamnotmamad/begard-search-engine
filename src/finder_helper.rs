//! Legacy finder-helper agent for the sorter / index-management role.
//!
//! The helper discovers OpenAI-compatible models from the configured endpoint
//! (`GET /models`), benchmarks a bounded set with a strict-JSON indexing probe
//! (`POST /chat/completions`), and persists the discovered models, benchmark
//! rows and best-model suggestions in SQLite so the sorter / index-management
//! agent always has fresh model information. It is OFF by default and only
//! runs when enabled with `--finder-helper-agent` / `FINDER_HELPER_AGENT_ENABLED`.
//!
//! When the model endpoint is unavailable or rate-limited (e.g. HTTP 429), the
//! cycle degrades gracefully: errors are recorded, the configured preferred
//! sorter model remains the fallback suggestion, and no request fails the
//! server.

use crate::config::FinderHelperConfig;
use crate::sorter;
use crate::store::{FinderBenchmarkRow, Store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A model discovered from `GET /models`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinderModel {
    pub id: String,
    #[serde(default)]
    pub owned_by: String,
}

/// Result of one finder-helper discovery + benchmark cycle.
#[derive(Debug, Clone, Default, Serialize)]
pub struct FinderHelperTickReport {
    pub enabled: bool,
    pub models_discovered: usize,
    pub models_stored: usize,
    pub benchmarks_run: usize,
    pub benchmarks_ok: usize,
    pub best_model: Option<String>,
    pub best_score: f64,
    pub suggested_model: Option<String>,
    pub suggestion_reason: String,
    pub errors: Vec<String>,
}

/// Small probe used to compare models for index-management usefulness.
pub const FINDER_PROBE_PROMPT: &str = "You are the Begard finder-helper probe. \
Reply ONLY with strict JSON and no markdown or prose. \
Propose compact, real Persian search-index enrichment candidates a Persian web \
search engine could learn: 3 terms, 2 topics and 2 search queries. \
Format exactly: {\"terms\":[\"...\"],\"topics\":[\"...\"],\"queries\":[\"...\"]}.";

pub struct FinderHelper {
    pub config: FinderHelperConfig,
    client: reqwest::Client,
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Parse an OpenAI-compatible `/models` response (also accepts a bare array
/// or a `models` array). Malformed entries are skipped, order is preserved
/// with the first occurrence winning.
pub fn parse_models_response(v: &Value) -> Result<Vec<FinderModel>, String> {
    let arr = v
        .get("data")
        .and_then(|d| d.as_array())
        .or_else(|| v.get("models").and_then(|m| m.as_array()))
        .or_else(|| v.as_array())
        .ok_or_else(|| "models response has no data array".to_string())?;
    let mut seen = BTreeMap::new();
    let mut out = Vec::new();
    for item in arr {
        let (id, owned_by) = if let Some(s) = item.as_str() {
            (s.trim().to_string(), String::new())
        } else if let Some(obj) = item.as_object() {
            let id = obj
                .get("id")
                .and_then(|x| x.as_str())
                .or_else(|| obj.get("name").and_then(|x| x.as_str()))
                .unwrap_or("")
                .trim()
                .to_string();
            let owned = obj
                .get("owned_by")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            (id, owned)
        } else {
            continue;
        };
        if id.is_empty() || seen.contains_key(&id) {
            continue;
        }
        seen.insert(id.clone(), ());
        out.push(FinderModel { id, owned_by });
    }
    if out.is_empty() {
        return Err("models response contained no usable model ids".into());
    }
    Ok(out)
}

/// Count usable non-empty strings inside the probe's JSON payload.
fn probe_useful_count(v: &Value) -> usize {
    let mut n = 0usize;
    for key in ["terms", "topics", "queries"] {
        if let Some(arr) = v.get(key).and_then(|x| x.as_array()) {
            n += arr
                .iter()
                .filter(|x| {
                    x.as_str()
                        .map(|s| !s.trim().is_empty() && s.chars().count() <= 80)
                        .unwrap_or(false)
                })
                .count();
        }
    }
    n
}

/// Validate and score a probe reply. Valid JSON with at least one usable
/// proposal scores highest; latency contributes up to 0.20 of the score.
pub fn score_probe_reply(content: &str, latency_ms: u64) -> (bool, f64, usize) {
    let parsed = sorter::extract_json_value(content).ok();
    let useful = parsed.as_ref().map(probe_useful_count).unwrap_or(0);
    let valid_json = parsed.as_ref().map(|v| v.is_object()).unwrap_or(false);
    let ok = valid_json && useful >= 1;
    let latency_score = if latency_ms <= 8000 {
        1.0
    } else if latency_ms >= 30000 {
        0.0
    } else {
        1.0 - (latency_ms.saturating_sub(8000) as f64 / 22000.0)
    };
    let score = if ok {
        let structure = (useful.min(9) as f64 / 9.0).clamp(0.0, 1.0);
        let base = 0.55 + 0.25 * structure + 0.20 * latency_score;
        (base * 10000.0).round() / 10000.0
    } else {
        0.0
    };
    (ok, score, useful.max(0))
}

impl FinderHelper {
    pub fn new(config: FinderHelperConfig) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(config.timeout_secs.clamp(5, 300)))
            .connect_timeout(Duration::from_secs(5))
            .user_agent("BegardFinderHelper/1.0")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { config, client }
    }

    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    fn apply_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let mut req = req;
        if !self.config.api_key.is_empty() {
            req = req.bearer_auth(&self.config.api_key);
        }
        if !self.config.provider.is_empty() {
            req = req.header("X-Provider", &self.config.provider);
        }
        req
    }

    /// Discover models exposed by the configured OpenAI-compatible endpoint.
    pub async fn discover_models(&self) -> Result<Vec<FinderModel>, String> {
        let req = self.apply_auth(self.client.get(self.config.models_url()));
        let resp = req
            .send()
            .await
            .map_err(|e| format!("finder models request failed: {e}"))?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "finder models HTTP {}: {}",
                status.as_u16(),
                body.chars().take(200).collect::<String>()
            ));
        }
        let v: Value = serde_json::from_str(&body)
            .map_err(|e| format!("finder models invalid JSON: {e}"))?;
        parse_models_response(&v)
    }

    /// Benchmark one model with the indexing probe.
    pub async fn benchmark_model(&self, model: &str) -> FinderBenchmarkRow {
        let req = self.apply_auth(
            self.client
                .post(self.config.chat_completions_url())
                .json(&json!({
                    "model": model,
                    "messages": [
                        {"role": "system", "content": "Return strict JSON only."},
                        {"role": "user", "content": FINDER_PROBE_PROMPT}
                    ],
                    "temperature": 0.1,
                    "max_tokens": 220,
                    "stream": false
                })),
        );
        let started = Instant::now();
        let mut row = FinderBenchmarkRow {
            id: 0,
            model: model.to_string(),
            ok: false,
            latency_ms: 0,
            score: 0.0,
            response_chars: 0,
            error: String::new(),
            tested_at: now_unix(),
        };
        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                row.latency_ms = started.elapsed().as_millis() as i64;
                row.error = format!("request failed: {e}");
                return row;
            }
        };
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        row.latency_ms = started.elapsed().as_millis() as i64;
        if !status.is_success() {
            row.error = format!(
                "HTTP {}: {}",
                status.as_u16(),
                body.chars().take(160).collect::<String>()
            );
            return row;
        }
        let v: Value = match serde_json::from_str(&body) {
            Ok(v) => v,
            Err(e) => {
                row.error = format!("invalid JSON response: {e}");
                return row;
            }
        };
        let content = v
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .map(sorter::message_content)
            .unwrap_or_default();
        row.response_chars = content.chars().count() as i64;
        if content.trim().is_empty() {
            row.error = "empty completion content".into();
            return row;
        }
        let (ok, score, _useful) = score_probe_reply(&content, row.latency_ms.max(0) as u64);
        row.ok = ok;
        row.score = score;
        if !ok {
            row.error = "reply was not a usable strict-JSON probe object".into();
        }
        row
    }

    /// Discover models, benchmark up to `max_models` (preferred model first),
    /// persist models/benchmarks/suggestions, and return the cycle report.
    pub async fn run_cycle(
        &self,
        store: &Arc<Mutex<Store>>,
        now: i64,
    ) -> FinderHelperTickReport {
        let mut report = FinderHelperTickReport {
            enabled: self.config.enabled,
            ..Default::default()
        };
        if !self.config.enabled {
            // Deterministic fallback: keep the configured preferred sorter
            // model as the persisted sorter/index-management suggestion
            // without touching the network.
            let fallback = if self.config.preferred_model.trim().is_empty() {
                self.config.model_fallback()
            } else {
                self.config.preferred_model.trim().to_string()
            };
            let reason = "finder-helper agent disabled; deterministic fallback kept the configured preferred sorter model".to_string();
            if let Ok(store) = store.lock() {
                let _ = store.finder_upsert_model(&fallback, &self.config.provider, "config", now);
                for role in ["sorter", "index-management"] {
                    let _ = store.finder_set_suggestion(role, &fallback, 0.0, &reason, now);
                }
                report.models_stored = store.finder_models(1000).len();
            }
            report.suggested_model = Some(fallback);
            report.suggestion_reason = reason;
            report.errors.push(
                "finder-helper agent disabled (enable with --finder-helper-agent); used preferred model fallback".into(),
            );
            return report;
        }
        let mut errors: Vec<String> = Vec::new();
        let discovered = match self.discover_models().await {
            Ok(models) => {
                report.models_discovered = models.len();
                models
            }
            Err(e) => {
                errors.push(e);
                Vec::new()
            }
        };
        // Preferred model is always a candidate and is stored even if discovery
        // fails, so the database still knows about the configured model.
        let mut candidates: Vec<String> = Vec::new();
        if !self.config.preferred_model.trim().is_empty() {
            candidates.push(self.config.preferred_model.trim().to_string());
        }
        for m in &discovered {
            if !candidates.iter().any(|c| c == &m.id) {
                candidates.push(m.id.clone());
            }
        }
        candidates.truncate(self.config.max_models.max(1));
        if let Ok(store) = store.lock() {
            for m in &discovered {
                let _ = store.finder_upsert_model(&m.id, &m.owned_by, "models", now);
            }
            if !self.config.preferred_model.trim().is_empty() {
                let _ = store.finder_upsert_model(
                    self.config.preferred_model.trim(),
                    &self.config.provider,
                    "config",
                    now,
                );
            }
            report.models_stored = store.finder_models(1000).len();
        }
        let mut best: Option<FinderBenchmarkRow> = None;
        for model in &candidates {
            let mut row = self.benchmark_model(model).await;
            if !row.ok && !row.error.is_empty() && errors.len() < 6 {
                errors.push(format!("{}: {}", row.model, row.error));
            }
            if let Ok(store) = store.lock() {
                if let Ok(id) = store.finder_record_benchmark(&row) {
                    row.id = id;
                }
            }
            report.benchmarks_run += 1;
            if row.ok {
                report.benchmarks_ok += 1;
                let better = match &best {
                    None => true,
                    Some(b) => row.score > b.score || (row.score == b.score && row.latency_ms < b.latency_ms),
                };
                if better {
                    best = Some(row);
                }
            }
        }
        let (suggested, score, reason) = match &best {
            Some(b) => (
                b.model.clone(),
                b.score,
                format!(
                    "best benchmarked model for index enrichment (score {:.2}, {} ms)",
                    b.score, b.latency_ms
                ),
            ),
            None => {
                let fallback = if self.config.preferred_model.trim().is_empty() {
                    self.config.model_fallback()
                } else {
                    self.config.preferred_model.trim().to_string()
                };
                (
                    fallback,
                    0.0,
                    if errors.is_empty() {
                        "preferred sorter model fallback (no successful benchmark)".into()
                    } else {
                        format!(
                            "preferred sorter model fallback; model endpoint unavailable: {}",
                            errors.first().cloned().unwrap_or_default()
                        )
                    },
                )
            }
        };
        report.best_model = best.as_ref().map(|b| b.model.clone());
        report.best_score = score;
        report.suggested_model = Some(suggested.clone());
        report.suggestion_reason = reason.clone();
        if let Ok(store) = store.lock() {
            for role in ["sorter", "index-management"] {
                let _ = store.finder_set_suggestion(role, &suggested, score, &reason, now);
            }
        }
        if best.is_none() && errors.is_empty() {
            errors.push("no benchmark succeeded; kept preferred model suggestion".into());
        }
        report.errors = errors;
        report
    }
}

impl FinderHelperConfig {
    /// Last-resort model label when no preferred model is configured.
    pub fn model_fallback(&self) -> String {
        "oc/deepseek-v4.1-flash-free".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_models_accepts_openai_and_array_shapes() {
        let v = json!({"data":[{"id":"a/one","owned_by":"oc"},{"id":"a/one","owned_by":"dup"},{"id":"b/two"},{"nope":1}]});
        let models = parse_models_response(&v).unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "a/one");
        assert_eq!(models[0].owned_by, "oc");
        assert_eq!(models[1].id, "b/two");
        let arr = json!(["m1", {"name":"m2"}]);
        let models = parse_models_response(&arr).unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[1].id, "m2");
        assert!(parse_models_response(&json!({"data":[]})).is_err());
    }

    #[test]
    fn probe_reply_scoring_prefers_structured_fast_json() {
        let good = r#"{"terms":["کوانتوم","فیزیک","انرژی"],"topics":["علم","فناوری"],"queries":["فیزیک کوانتومی","انرژی هسته‌ای"]}"#;
        let (ok, score, useful) = score_probe_reply(good, 1200);
        assert!(ok);
        assert_eq!(useful, 7);
        assert!(score > 0.7, "{score}");
        let (ok_slow, slow_score, _) = score_probe_reply(good, 25000);
        assert!(ok_slow);
        assert!(slow_score < score);
        let (bad_ok, bad_score, _) = score_probe_reply("not json at all", 1000);
        assert!(!bad_ok);
        assert_eq!(bad_score, 0.0);
        let (empty_ok, _, _) = score_probe_reply(r#"{"terms":[]}"#, 1000);
        assert!(!empty_ok);
    }

    #[tokio::test]
    async fn disabled_helper_returns_report_without_network() {
        let cfg = FinderHelperConfig::default();
        assert!(!cfg.enabled);
        let helper = FinderHelper::new(cfg);
        let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let report = helper.run_cycle(&store, 123).await;
        assert!(!report.enabled);
        assert_eq!(report.models_discovered, 0);
        assert_eq!(report.benchmarks_run, 0);
        assert!(report.errors[0].contains("disabled"));
    }

    #[test]
    fn finder_config_defaults_off_and_public_info_hides_key() {
        let c = FinderHelperConfig::default();
        assert!(!c.enabled);
        assert_eq!(c.max_models, 8);
        let info = c.public_info();
        assert_eq!(info["enabled"], false);
        assert!(info.get("api_key").is_none());
        assert_eq!(info["api_key_set"], false);
        assert!(info["models_url"].as_str().unwrap().ends_with("/models"));
    }

    #[tokio::test]
    async fn enabled_helper_falls_back_to_preferred_model_when_unreachable() {
        let cfg = FinderHelperConfig {
            enabled: true,
            base_url: "http://127.0.0.1:1/v1".into(),
            preferred_model: "local/preferred-model".into(),
            max_models: 2,
            timeout_secs: 5,
            ..FinderHelperConfig::default()
        };
        let helper = FinderHelper::new(cfg);
        let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let report = helper.run_cycle(&store, 777).await;
        assert!(report.enabled);
        assert!(report.models_discovered == 0);
        assert_eq!(report.benchmarks_run, 1);
        assert_eq!(report.benchmarks_ok, 0);
        assert_eq!(report.suggested_model.as_deref(), Some("local/preferred-model"));
        assert!(!report.errors.is_empty());
        assert!(report.errors.iter().any(|e| e.contains("request failed") || e.contains("HTTP")));
        let st = store.lock().unwrap();
        let suggestions = st.finder_suggestions();
        assert!(suggestions.iter().any(|s| s.role == "sorter" && s.model == "local/preferred-model"));
        assert!(suggestions.iter().any(|s| s.role == "index-management" && s.model == "local/preferred-model"));
        assert_eq!(st.finder_models(10).len(), 1);
        assert_eq!(st.finder_benchmarks(10).len(), 1);
    }
}
