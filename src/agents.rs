//! Unified background agent registry.
//!
//! Every non-chat background worker shares the same spec/status shape and the
//! same optional-AI contract: each worker can run without an LLM using a
//! documented deterministic fallback algorithm. The agents are:
//!
//! - `crawler` — Wave-500/adaptive SQLite frontier crawler + page recursion
//! - `discovery` — keyless `ddgs` web-search discovery (no Google/API keys)
//! - `result-sort` — result-quality / sorting optimization agent (strict
//!   quality gate + keyless external search + crawl/index rescue)
//! - `sorter` — lexicon/topic enrichment (LLM optional, keyless translation
//!   and local learned co-occurrence fallback)
//! - `finder-helper` — model discovery/benchmark helper for the sorter
//!   (preferred-model deterministic fallback)
//!
//! The user-facing chat/summary AI agent (`ai_agent.rs`) is intentionally the
//! only AI feature outside this registry; it is also optional and falls back
//! to grounded extractive answers when its model is disabled/unavailable.

use crate::config::{FinderHelperConfig, ResultAgentConfig, SorterConfig};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;

/// Stable ordering used by APIs, CLI and the admin panel.
pub const AGENT_ORDER: &[&str] = &[
    "crawler",
    "discovery",
    "result-sort",
    "sorter",
    "finder-helper",
];

/// Static description of a background agent and its deterministic fallback.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentSpec {
    pub id: String,
    pub title: String,
    pub description: String,
    pub enabled: bool,
    pub llm_optional: bool,
    pub interval_secs: u64,
    pub deterministic_fallback: String,
}

/// Runtime telemetry for one agent run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct AgentRunStatus {
    pub id: String,
    pub running: bool,
    pub runs: u64,
    pub last_run_unix: u64,
    pub last_took_ms: u64,
    pub last_summary: String,
    pub last_error: Option<String>,
}

/// Combined spec + runtime status returned by `/api/v1/agents`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentView {
    pub id: String,
    pub title: String,
    pub description: String,
    pub enabled: bool,
    pub llm_optional: bool,
    pub interval_secs: u64,
    pub deterministic_fallback: String,
    pub status: AgentRunStatus,
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Shared in-memory status registry for all background agents.
#[derive(Default)]
pub struct AgentRegistry {
    inner: Mutex<HashMap<String, AgentRunStatus>>,
}

impl AgentRegistry {
    pub fn mark_start(&self, id: &str) {
        if let Ok(mut map) = self.inner.lock() {
            let st = map
                .entry(id.to_string())
                .or_insert_with(|| AgentRunStatus {
                    id: id.to_string(),
                    ..Default::default()
                });
            st.id = id.to_string();
            st.running = true;
        }
    }

    pub fn mark_finish(
        &self,
        id: &str,
        took_ms: u64,
        summary: impl Into<String>,
        error: Option<String>,
    ) {
        if let Ok(mut map) = self.inner.lock() {
            let st = map
                .entry(id.to_string())
                .or_insert_with(|| AgentRunStatus {
                    id: id.to_string(),
                    ..Default::default()
                });
            st.id = id.to_string();
            st.running = false;
            st.runs = st.runs.saturating_add(1);
            st.last_run_unix = now_unix();
            st.last_took_ms = took_ms;
            st.last_summary = summary.into();
            st.last_error = error;
        }
    }

    pub fn snapshot(&self, specs: &[AgentSpec]) -> Vec<AgentView> {
        let map = self.inner.lock().ok();
        specs
            .iter()
            .map(|s| {
                let status = map
                    .as_ref()
                    .and_then(|m| m.get(&s.id))
                    .cloned()
                    .unwrap_or_else(|| AgentRunStatus {
                        id: s.id.clone(),
                        ..Default::default()
                    });
                AgentView {
                    id: s.id.clone(),
                    title: s.title.clone(),
                    description: s.description.clone(),
                    enabled: s.enabled,
                    llm_optional: s.llm_optional,
                    interval_secs: s.interval_secs,
                    deterministic_fallback: s.deterministic_fallback.clone(),
                    status,
                }
            })
            .collect()
    }
}

/// Build the unified agent specs from the current runtime configuration.
pub fn specs(
    crawler_enabled: bool,
    crawler_interval_secs: u64,
    discovery_enabled: bool,
    discovery_interval_secs: u64,
    result: &ResultAgentConfig,
    sorter: &SorterConfig,
    finder: &FinderHelperConfig,
) -> Vec<AgentSpec> {
    let crawler_interval = if crawler_interval_secs == 0 {
        10
    } else {
        crawler_interval_secs
    };
    vec![
        AgentSpec {
            id: "crawler".into(),
            title: "Crawler wave".into(),
            description: "24/7 deterministic Wave-500/adaptive crawl loop: claims one URL per distinct site, follows internal pages page-by-page, discovers external seeds and persists the SQLite frontier + docs.json.".into(),
            enabled: crawler_enabled,
            llm_optional: false,
            interval_secs: crawler_interval,
            deterministic_fallback: "Wave-500 distinct-site + AIMD adaptive window over SQLite crawl_queue with page-by-page recursion; no LLM involved".into(),
        },
        AgentSpec {
            id: "discovery".into(),
            title: "Keyless web discovery".into(),
            description: "Searches the web with the keyless ddgs backend chain (Yandex/Yahoo/Brave/Startpage/Mojeek/Wikipedia/DuckDuckGo HTML/Lite/API, never Google) for gap queries and Persian topics and feeds fresh URLs into the crawl frontier.".into(),
            enabled: discovery_enabled,
            llm_optional: false,
            interval_secs: discovery_interval_secs,
            deterministic_fallback: "Keyless ddgs backend fallback chain with throttled daily quota and gap/popular/topic query planner".into(),
        },
        AgentSpec {
            id: "result-sort".into(),
            title: "Result quality & sorting agent".into(),
            description: "Unified result-optimization worker: scans weak recent queries, runs the strict Google-level quality gate (with optional LLM assessment) and triggers keyless external search + crawl/index rescue so low-quality or sparse result pages are improved.".into(),
            enabled: result.enabled,
            llm_optional: true,
            interval_secs: result.interval_secs,
            deterministic_fallback: "Strict deterministic quality gate (subject coverage in title/domain, minimum result count, score threshold) + lexical heuristic re-ranker + keyless ddgs external search + crawl/index rescue; works with all LLMs disabled".into(),
        },
        AgentSpec {
            id: "sorter".into(),
            title: "Lexicon & topic sorter".into(),
            description: "Grows the bilingual Persian/English lexicon and site topic profiles from unknown corpus/learned terms; optionally enriched by the configured sorter LLM.".into(),
            enabled: sorter.enabled || sorter.auto_lexicon,
            llm_optional: true,
            interval_secs: sorter.interval_secs,
            deterministic_fallback: "Keyless Google/MyMemory translation growth plus deterministic learned co-occurrence association network and automatic site-topic rebuild (no LLM)".into(),
        },
        AgentSpec {
            id: "finder-helper".into(),
            title: "Finder helper".into(),
            description: "Discovers OpenAI-compatible models from the configured endpoint, benchmarks them with a strict-JSON indexing probe and persists sorter/index-management model suggestions.".into(),
            enabled: finder.enabled,
            llm_optional: true,
            interval_secs: finder.interval_secs,
            deterministic_fallback: "Configured preferred sorter model fallback with deterministic benchmark scoring; persists the preferred-model suggestion when the endpoint is disabled/unavailable".into(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unified_specs_cover_all_non_chat_agents_and_have_fallbacks() {
        let specs = specs(
            true,
            10,
            false,
            600,
            &ResultAgentConfig::default(),
            &SorterConfig::default(),
            &FinderHelperConfig::default(),
        );
        assert_eq!(specs.len(), 5);
        for spec in &specs {
            assert!(!spec.deterministic_fallback.is_empty(), "{} needs fallback", spec.id);
            assert!(!spec.description.is_empty(), "{} needs description", spec.id);
            assert!(!spec.title.is_empty());
        }
        assert!(!specs.iter().any(|s| s.id == "chat" || s.id == "ai-agent"));
        let ids: Vec<&str> = specs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, AGENT_ORDER);
        assert!(!specs.iter().find(|s| s.id == "result-sort").unwrap().enabled);
        assert!(specs.iter().find(|s| s.id == "crawler").unwrap().enabled);
        assert!(specs.iter().find(|s| s.id == "result-sort").unwrap().llm_optional);
        assert!(!specs.iter().find(|s| s.id == "discovery").unwrap().enabled);
    }

    #[test]
    fn registry_records_runs_and_errors() {
        let reg = AgentRegistry::default();
        reg.mark_start("result-sort");
        reg.mark_finish(
            "result-sort",
            42,
            "rescued 2 queries",
            Some("one query failed".into()),
        );
        let specs = specs(
            false,
            10,
            true,
            600,
            &ResultAgentConfig::default(),
            &SorterConfig::default(),
            &FinderHelperConfig::default(),
        );
        let views = reg.snapshot(&specs);
        let rs = views.iter().find(|v| v.id == "result-sort").unwrap();
        assert_eq!(rs.status.runs, 1);
        assert_eq!(rs.status.last_took_ms, 42);
        assert_eq!(rs.status.last_summary, "rescued 2 queries");
        assert_eq!(rs.status.last_error.as_deref(), Some("one query failed"));
        assert!(!rs.status.running);
        assert!(rs.status.last_run_unix > 0);
    }
}
