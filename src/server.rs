//! HTTP server: SSR search pages + JSON API (Axum).
//! Routes: `/`, `/search`, `/api/v1/search`, `/api/v1/suggest`,
//! `/api/v1/crawl` (POST), `/api/v1/stats`, `/api/v1/trending`, `/health`.

use crate::accounts;
use crate::agents;
use crate::ai_agent::{AiAgent, AiEvent, AiResult, AiSource, AnswerMode, SearchFn};
use crate::ai_pipeline;
use crate::ai_sort;
use crate::config::{self, AiConfig, FinderHelperConfig, ResultAgentConfig, SorterConfig};
use crate::crawl_admin::{self, CrawlControl, CrawlControlPatch};
use crate::crawl_policy;
use crate::crawler;
use crate::fetch;
use crate::finder_helper::{FinderHelper, FinderHelperTickReport};
use crate::live_feedback;
use crate::safe_search;
use crate::web_discovery::{self, DiscoveryConfig};
use crate::sorter::{SorterAgent, WordCycleReport};
use crate::topics::{self, SiteTopicProfile, TopicsStore};
use crate::search_rescue;
use crate::index::{
    html_escape, is_homepage, is_low_value_doc, is_news_doc, parse_query, scoring_terms,
    sitelinks_eligible, Doc, Index,
};
use crate::store::{QueueFilter, QueueItem, Store, User};
use crate::tokenizer::tokenize;
use axum::{
    body::Body,
    extract::{Path, Query, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use futures_util::stream;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, RwLock};
use tokio::task::JoinSet;

/// Ask glibc to return freed heap pages to the OS after the whole index is
/// rebuilt/swapped. Without this, repeated 64-worker crawl ticks accumulate
/// freed arenas and RSS climbs past 4GB even though live memory is ~1GB.
#[cfg(target_env = "gnu")]
fn trim_allocator() {
    extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    unsafe {
        malloc_trim(0);
    }
}
#[cfg(not(target_env = "gnu"))]
fn trim_allocator() {}

/// Run CPU-heavy synchronous work without occupying a Tokio worker that
/// serves HTTP requests. On the production multi-thread runtime this hands
/// the worker's tasks to a replacement thread (`block_in_place`); under
/// single-threaded test runtimes it simply runs inline.
fn block_cpu<F, R>(f: F) -> R
where
    F: FnOnce() -> R,
{
    let multi = tokio::runtime::Handle::try_current()
        .map(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
        .unwrap_or(false);
    if multi {
        tokio::task::block_in_place(f)
    } else {
        f()
    }
}

/// Background auto-crawl telemetry (also exposed via `/api/v1/crawler`).
#[derive(Debug, Clone, Serialize, Default)]
pub struct AutoCrawlStatus {
    pub enabled: bool,
    /// 24/7 light crawler: one recrawl + a small mixed batch each tick.
    pub light: bool,
    pub cycles: u64,
    pub added_total: usize,
    pub pages_added_total: usize,
    pub recrawled_total: usize,
    pub failed_total: usize,
    pub last_added: usize,
    pub last_pages: usize,
    pub last_recrawled: usize,
    pub last_failed: usize,
    pub last_cycle_unix: u64,
    pub last_error: Option<String>,
    pub queue_pending: usize,
    pub queue_crawled: usize,
    pub queue_failed: usize,
    pub vocabulary: usize,
    pub learned_edges: usize,
    /// Parallel crawler pool configuration + per-role telemetry.
    pub workers: usize,
    pub new_site_workers: usize,
    pub main_section_workers: usize,
    pub misc_page_workers: usize,
    pub worker_plan: Vec<String>,
    pub last_by_role: std::collections::BTreeMap<String, usize>,
    /// Current congestion-adaptive in-flight window (up to the worker pool).
    pub adaptive_window: usize,
}

/// Sorter-agent telemetry exposed via `/api/v1/sorter`.
#[derive(Debug, Clone, Serialize, Default)]
pub struct SorterStatus {
    pub enabled: bool,
    pub running: bool,
    pub cycles: u64,
    pub words_requested_total: usize,
    pub agent_entries_total: usize,
    pub translated_total: usize,
    pub added_total: usize,
    pub sites_enriched_total: usize,
    pub last_words: usize,
    pub last_agent_entries: usize,
    pub last_translated: usize,
    pub last_added: usize,
    pub last_sites_enriched: usize,
    pub last_cycle_unix: u64,
    pub last_error: Option<String>,
    pub model: String,
    pub provider: String,
    pub base_url: String,
    pub api_type: String,
    pub auto_lexicon: bool,
    pub lexicon_entries: usize,
    pub topics_sites: usize,
}

/// Legacy finder-helper telemetry exposed via `/api/v1/finder-helper`.
#[derive(Debug, Clone, Serialize, Default)]
pub struct FinderHelperStatus {
    pub enabled: bool,
    pub running: bool,
    pub cycles: u64,
    pub models_discovered_total: usize,
    pub benchmarks_total: usize,
    pub benchmarks_ok_total: usize,
    pub models_stored: usize,
    pub last_models_discovered: usize,
    pub last_benchmarks_run: usize,
    pub last_benchmarks_ok: usize,
    pub best_model: Option<String>,
    pub best_score: f64,
    pub suggested_model: Option<String>,
    pub last_run_unix: u64,
    pub last_error: Option<String>,
}

/// AI answer agent telemetry exposed via `/api/v1/ai/status`.
#[derive(Debug, Clone, Serialize, Default)]
pub struct AiStatus {
    pub enabled: bool,
    pub model: String,
    pub provider: String,
    pub base_url: String,
    pub api_type: String,
    pub max_sources: usize,
    pub style: String,
    pub requests: u64,
    pub llm_ok: u64,
    pub fallback: u64,
    pub errors: u64,
    pub active_streams: u64,
    pub cache_hits: u64,
    pub last_error: Option<String>,
    pub last_query: String,
    pub last_took_ms: u64,
    pub last_used_llm: bool,
}

pub struct AppState {
    pub index: Arc<RwLock<Index>>,
    pub data_dir: PathBuf,
    /// Last-seen `docs.json` (mtime, len) — drives the hot-reload watcher.
    last_seen: std::sync::Mutex<Option<(std::time::SystemTime, u64)>>,
    /// Fetched site icons keyed by domain (success-only, in-memory).
    favicons: Arc<RwLock<HashMap<String, (Vec<u8>, String)>>>,
    /// Durable SQLite store: docs mirror, learned lexicon, crawl frontier,
    /// search log (WAL mode).
    pub store: Arc<std::sync::Mutex<Store>>,
    /// Serializes background/manual auto-crawl cycles.
    crawl_lock: tokio::sync::Mutex<()>,
    /// Serializes corpus persistence phases (docs.json write + index swap)
    /// across auto-crawl ticks, reloads and search-rescue additions.
    persist_lock: tokio::sync::Mutex<()>,
    /// Serializes appends to the live-feedback CSV user log.
    feedback_lock: std::sync::Mutex<()>,
    /// Serializes keyless web-search discovery cycles (background poll + manual admin run).
    discovery_lock: tokio::sync::Mutex<()>,
    /// Auto-crawl switch (serve starts it on unless disabled).
    pub auto_crawl: AtomicBool,
    pub crawl_status: Arc<std::sync::Mutex<AutoCrawlStatus>>,
    /// Role-split parallel crawler worker pool configuration.
    pub crawler_workers: config::CrawlerWorkersConfig,
    /// Congestion-adaptive in-flight request window (starts moderate, ramps
    /// toward the 500-lane wave ceiling, backs off on connect timeouts).
    pub crawl_window: AtomicUsize,
    /// Sorter AI agent + keyless translation growth worker.
    pub sorter: Arc<SorterAgent>,
    pub sorter_status: Arc<std::sync::Mutex<SorterStatus>>,
    /// Automatically generated site-topic profiles (`<data>/topics.json`).
    pub topics: Arc<RwLock<TopicsStore>>,
    /// AI answer agent (streaming AI Overview + AI Mode chat).
    pub ai: Arc<AiAgent>,
    pub ai_status: Arc<std::sync::Mutex<AiStatus>>,
    /// Legacy finder-helper agent (model discovery, benchmark, suggestions).
    pub finder_helper: Arc<FinderHelper>,
    pub finder_helper_status: Arc<std::sync::Mutex<FinderHelperStatus>>,
    /// Unified result-quality/sorting background agent config (OFF by default).
    pub result_agent_config: ResultAgentConfig,
    /// Shared status registry for all non-chat background agents.
    pub agents: Arc<agents::AgentRegistry>,
    /// Short-lived cache for the expensive homepage aggregate (docs scan).
    home_cache: std::sync::Mutex<Option<(std::time::Instant, serde_json::Value)>>,
    site_toggle_token: Option<String>,
    site_disabled: AtomicBool,
}

impl AppState {
    pub fn new(index: Index, data_dir: PathBuf) -> Self {
        config::load_dotenv();
        let stamp = file_stamp(&data_dir);
        let sorter_config = SorterConfig::from_env();
        let initial_lexicon = index.lexicon().clone();
        // Build deterministic site-topic profiles now and preserve any
        // agent-written summaries from the previous topics.json.
        let fresh_topics = topics::build_site_topics(index.docs(), &initial_lexicon);
        let previous_topics = TopicsStore::load(&topics::topics_path(&data_dir));
        let merged_topics = topics::merge_profiles(fresh_topics, &previous_topics);
        let _ = merged_topics.save(&topics::topics_path(&data_dir));
        let topic_sites = merged_topics.sites.len();
        let lex_entries = initial_lexicon.len();
        let sorter = SorterAgent::new(sorter_config);
        let sorter_info = sorter.config.clone();
        let ai_config = AiConfig::from_env();
        let ai_info = ai_config.clone();
        let finder_config = FinderHelperConfig::from_env();
        let finder_info = finder_config.clone();
        let result_agent_config = ResultAgentConfig::from_env();
        let mut store = Store::open(&data_dir)
            .or_else(|_| Store::open_in_memory())
            .expect("sqlite store");
        let _ = store.sync_docs(index.docs());
        let _ = store.save_model(index.learned_model());
        let known_domains: HashSet<String> = index
            .docs()
            .iter()
            .map(|d| d.domain.trim_start_matches("www.").to_lowercase())
            .collect();
        // Frontier hygiene: drop stale pending rows for domains already in the
        // corpus (e.g. after a bulk seed crawl or a restore from docs.json).
        let _ = store.queue_drop_indexed(&known_domains);
        let counts = store.queue_counts();
        let vocab = index.vocabulary_len();
        let edges = index.learned_edge_count();
        let crawler_workers = config::CrawlerWorkersConfig::from_env();
        let plan_keys: Vec<String> = crawler::role_plan(
            crawler_workers.workers,
            crawler_workers.new_site,
            crawler_workers.main_section,
            crawler_workers.misc_page,
        )
        .iter()
        .map(|r| r.key().to_string())
        .collect();
        AppState {
            index: Arc::new(RwLock::new(index)),
            data_dir,
            last_seen: std::sync::Mutex::new(stamp),
            favicons: Arc::new(RwLock::new(HashMap::new())),
            store: Arc::new(std::sync::Mutex::new(store)),
            crawl_lock: tokio::sync::Mutex::new(()),
            persist_lock: tokio::sync::Mutex::new(()),
            feedback_lock: std::sync::Mutex::new(()),
            discovery_lock: tokio::sync::Mutex::new(()),
            auto_crawl: AtomicBool::new(true),
            crawl_status: Arc::new(std::sync::Mutex::new(AutoCrawlStatus {
                enabled: true,
                light: true,
                queue_pending: counts.pending,
                queue_crawled: counts.crawled,
                queue_failed: counts.failed,
                vocabulary: vocab,
                learned_edges: edges,
                workers: crawler_workers.workers,
                new_site_workers: crawler_workers.new_site,
                main_section_workers: crawler_workers.main_section,
                misc_page_workers: crawler_workers.misc_page,
                worker_plan: plan_keys,
                ..Default::default()
            })),
            crawler_workers,
            crawl_window: AtomicUsize::new(32),
            sorter: Arc::new(sorter),
            sorter_status: Arc::new(std::sync::Mutex::new(SorterStatus {
                enabled: sorter_info.enabled,
                model: sorter_info.model.clone(),
                provider: sorter_info.provider.clone(),
                base_url: sorter_info.base_url.clone(),
                api_type: sorter_info.api_type.clone(),
                auto_lexicon: sorter_info.auto_lexicon,
                lexicon_entries: lex_entries,
                topics_sites: topic_sites,
                ..Default::default()
            })),
            topics: Arc::new(RwLock::new(merged_topics)),
            ai: Arc::new(AiAgent::new(ai_config)),
            ai_status: Arc::new(std::sync::Mutex::new(AiStatus {
                enabled: ai_info.enabled,
                model: ai_info.model.clone(),
                provider: ai_info.provider.clone(),
                base_url: ai_info.base_url.clone(),
                api_type: ai_info.api_type.clone(),
                max_sources: ai_info.max_sources,
                style: ai_info.style.clone(),
                ..Default::default()
            })),
            finder_helper: Arc::new(FinderHelper::new(finder_config)),
            finder_helper_status: Arc::new(std::sync::Mutex::new(FinderHelperStatus {
                enabled: finder_info.enabled,
                models_stored: 0,
                ..Default::default()
            })),
            result_agent_config,
            agents: Arc::new(agents::AgentRegistry::default()),
            home_cache: std::sync::Mutex::new(None),
            site_toggle_token: {
                let t = config::env_string("BEGARD_DISABLE_TOKEN", "");
                (!t.is_empty()).then_some(t)
            },
            site_disabled: AtomicBool::new(false),
        }
    }

    /// Live crawl/settings control snapshot loaded from SQLite.
    pub fn control_snapshot(&self) -> CrawlControl {
        self.store
            .lock()
            .map(|st| CrawlControl::load(&st))
            .unwrap_or_default()
    }

    /// Effective Safe Search state for a request: admin-forced ON overrides
    /// the user's choice; otherwise the user's `safe_search` choice applies
    /// (default ON when not supplied).
    pub fn resolve_safe_search(&self, requested: Option<bool>) -> bool {
        let control = self.control_snapshot();
        if control.safe_search_forced {
            true
        } else {
            requested.unwrap_or(true)
        }
    }

    /// Default Safe Search state for background jobs (respects admin force;
    /// otherwise safe by default).
    pub fn default_safe_search(&self) -> bool {
        true
    }

    pub fn effective_search_agent(&self) -> bool {
        self.control_snapshot()
            .search_agent
            .unwrap_or(self.ai.config.enabled)
    }

    pub fn effective_ai_sort(&self) -> bool {
        self.control_snapshot().ai_sort.unwrap_or(self.ai.config.ai_sort)
    }

    pub fn effective_web_fetch(&self) -> bool {
        self.control_snapshot().web_fetch.unwrap_or(self.ai.config.web_fetch)
    }

    pub fn effective_rescue(&self) -> bool {
        self.control_snapshot().rescue.unwrap_or(self.ai.config.rescue)
    }

    pub fn effective_sorter_agent(&self) -> bool {
        self.control_snapshot().sorter_agent.unwrap_or(
            self.sorter.config.enabled || self.sorter.config.auto_lexicon,
        )
    }

    pub fn effective_finder_helper_agent(&self) -> bool {
        self.control_snapshot()
            .finder_helper_agent
            .unwrap_or(self.finder_helper.config.enabled)
    }

    pub fn effective_result_agent(&self) -> bool {
        self.control_snapshot()
            .result_agent
            .unwrap_or(self.result_agent_config.enabled)
    }
}

/// Snapshot of every unified background agent (spec + live status). Loads the
/// persisted crawl control so enabled flags and intervals reflect live admin
/// changes without restarting the server.
pub fn agents_snapshot(state: &AppState) -> Vec<agents::AgentView> {
    let control = state.control_snapshot();
    let auto_enabled = control.auto_enabled;
    let paused = control.paused;
    let interval_secs = control.interval_secs;
    let discovery_enabled = control.discovery_enabled;
    let crawler_enabled =
        state.auto_crawl.load(Ordering::Relaxed) && auto_enabled && !paused;
    let discovery_cfg = DiscoveryConfig::from_env();
    let mut result_cfg = state.result_agent_config.clone();
    if let Some(v) = control.result_agent {
        result_cfg.enabled = v;
    }
    let mut sorter_cfg = state.sorter.config.clone();
    if let Some(v) = control.sorter_agent {
        sorter_cfg.enabled = v;
        if !v {
            sorter_cfg.auto_lexicon = false;
        }
    }
    let mut finder_cfg = state.finder_helper.config.clone();
    if let Some(v) = control.finder_helper_agent {
        finder_cfg.enabled = v;
    }
    let specs = agents::specs(
        crawler_enabled,
        interval_secs,
        discovery_enabled,
        discovery_cfg.interval_secs,
        &result_cfg,
        &sorter_cfg,
        &finder_cfg,
    );
    state.agents.snapshot(&specs)
}

fn docs_path(dir: &PathBuf) -> PathBuf {
    dir.join("docs.json")
}

fn file_stamp(dir: &PathBuf) -> Option<(std::time::SystemTime, u64)> {
    let md = std::fs::metadata(docs_path(dir)).ok()?;
    let mtime = md.modified().ok()?;
    Some((mtime, md.len()))
}

fn load_docs_from_db(dir: &PathBuf) -> Vec<Doc> {
    Store::open(dir)
        .and_then(|s| s.load_docs())
        .unwrap_or_default()
}

/// Reassign fresh ids to any duplicate document ids (keeps the first
/// occurrence). Returns true when something changed.
pub fn heal_doc_ids(docs: &mut [Doc]) -> bool {
    let mut seen: HashSet<usize> = HashSet::new();
    let mut next_id = docs.iter().map(|d| d.id + 1).max().unwrap_or(0);
    let mut changed = false;
    for d in docs.iter_mut() {
        if !seen.insert(d.id) {
            d.id = next_id;
            seen.insert(next_id);
            next_id += 1;
            changed = true;
        }
    }
    changed
}

/// Atomic persist: write a temp file in the same directory, then rename, so
/// a running server never reads a half-written `docs.json`. Also mirrors the
/// corpus + learned lexicon into SQLite (`begard.db`).
fn write_docs_json(dir: &PathBuf, docs: &[Doc]) -> Result<(), String> {
    use std::io::Write;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("docs.json.tmp");
    {
        let file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        let mut writer = std::io::BufWriter::with_capacity(1 << 20, file);
        serde_json::to_writer(&mut writer, docs).map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, docs_path(dir)).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn save_docs(dir: &PathBuf, docs: &[Doc]) -> Result<(), String> {
    // Avoid cloning the whole corpus on every persist: only copy when the
    // corpus actually still contains duplicate ids needing repair.
    let mut seen: HashSet<usize> = HashSet::new();
    let healed = if docs.iter().any(|d| !seen.insert(d.id)) {
        let mut copy = docs.to_vec();
        heal_doc_ids(&mut copy);
        Some(copy)
    } else {
        None
    };
    let slice: &[Doc] = healed.as_deref().unwrap_or(docs);
    write_docs_json(dir, slice)?;
    if let Err(e) = sync_store(dir, slice) {
        eprintln!("sqlite sync skipped: {e}");
    }
    Ok(())
}

fn sync_store(dir: &PathBuf, docs: &[Doc]) -> Result<(), String> {
    let mut store = Store::open(dir)?;
    store.sync_docs(docs)?;
    let model = crate::learn::learn_from_docs(docs);
    store.save_model(&model)?;
    Ok(())
}

pub fn load_docs(dir: &PathBuf) -> Vec<Doc> {
    match std::fs::read_to_string(docs_path(dir)) {
        Ok(text) => match serde_json::from_str::<Vec<Doc>>(&text) {
            Ok(mut docs) => {
                let healed = heal_doc_ids(&mut docs);
                let tagged = crate::safe_search::backfill_docs(&mut docs);
                if healed || tagged > 0 {
                    if healed {
                        eprintln!("healed duplicate document ids in {}", docs_path(dir).display());
                    }
                    if tagged > 0 {
                        eprintln!(
                            "safe-search reclassified {tagged} documents in {}",
                            docs_path(dir).display()
                        );
                    }
                    if let Err(e) = save_docs(dir, &docs) {
                        eprintln!("could not persist updated docs: {e}");
                    }
                }
                docs
            }
            Err(_) => load_docs_from_db(dir),
        },
        Err(_) => load_docs_from_db(dir),
    }
}

/// Acquire the live index write lock without parking in the fair async
/// writer queue. Tokio's `RwLock` is write-preferring: an awaiting writer
/// makes every new reader (including `/health` and searches) wait behind
/// long-lived read guards such as the sorter's topic rebuild. Polling
/// `try_write` avoids that head-of-line blocking.
async fn write_index(state: &AppState) -> tokio::sync::RwLockWriteGuard<'_, Index> {
    loop {
        match state.index.try_write() {
            Ok(guard) => return guard,
            Err(_) => tokio::time::sleep(Duration::from_millis(2)).await,
        }
    }
}

/// Replace the live index and drop the old snapshot outside the write lock.
/// Deallocating a 30k-doc index can take seconds; doing it while holding the
/// write lock stalled `/health` and search readers on every rebuild.
async fn replace_index(state: &AppState, new_index: Index) {
    let old = {
        let mut idx = write_index(state).await;
        std::mem::replace(&mut *idx, new_index)
    };
    // Deallocation is CPU-heavy too; let the runtime hand this worker's HTTP
    // tasks to a replacement thread while the old snapshot is freed.
    block_cpu(|| drop(old));
}

/// Force-read the corpus file and swap the in-memory index. `Err` leaves the
/// current index untouched (e.g. file missing or invalid JSON mid-write).
async fn swap_from_disk(state: &AppState) -> Result<usize, String> {
    let _persist = state.persist_lock.lock().await;
    let new_index = block_cpu(|| -> Result<Index, String> {
        let text = std::fs::read_to_string(docs_path(&state.data_dir))
            .map_err(|e| format!("cannot read docs.json: {e}"))?;
        let docs: Vec<Doc> =
            serde_json::from_str(&text).map_err(|e| format!("invalid docs.json: {e}"))?;
        Ok(Index::from_docs(docs))
    })?;
    let n = new_index.len();
    block_cpu(|| {
        if let Ok(mut store) = state.store.lock() {
            let _ = store.sync_docs(new_index.docs());
            let _ = store.save_model(new_index.learned_model());
        }
    });
    replace_index(state, new_index).await;
    if let Ok(mut seen) = state.last_seen.lock() {
        *seen = file_stamp(&state.data_dir);
    }
    Ok(n)
}

/// Reload only when `docs.json` (mtime, size) changed since the last check.
async fn reload_if_changed(state: &AppState) {
    // Serialize with auto-crawl cycles: while a cycle is saving/rebuilding the
    // index, the watcher must not rebuild the same corpus a second time.
    let _guard = state.crawl_lock.lock().await;
    let Some(stamp) = file_stamp(&state.data_dir) else { return };
    let changed = state
        .last_seen
        .lock()
        .map(|seen| *seen != Some(stamp))
        .unwrap_or(false);
    if !changed {
        return;
    }
    match swap_from_disk(state).await {
        Ok(n) => eprintln!(
            "hot-reloaded {}: {n} docs",
            docs_path(&state.data_dir).display()
        ),
        Err(e) => eprintln!("reload skipped: {e}"),
    }
}

/// Spawn the background hot-reload loop (polls every 3s). Lets a separately
/// running crawler update what the live server serves without a restart.
pub fn start_reload_watcher(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            reload_if_changed(&state).await;
        }
    });
}

/// Result of one automatic crawl cycle (returned by `POST /api/v1/auto-crawl`).
#[derive(Debug, Clone, Serialize, Default)]
pub struct AutoCrawlReport {
    /// New-site URLs added to the persistent frontier this cycle.
    pub seeded_queue: usize,
    /// New internal page URLs added to the persistent frontier this cycle.
    pub seeded_pages: usize,
    pub attempted: usize,
    /// Total new docs appended (new sites + internal pages).
    pub added_docs: usize,
    /// New docs that were internal pages of known sites.
    pub added_pages: usize,
    pub added_domains: Vec<String>,
    /// Existing docs refreshed (24/7 recrawl rotation).
    pub recrawled: usize,
    pub failed: usize,
    pub vocabulary: usize,
    pub learned_edges: usize,
    pub queue_pending: usize,
    pub queue_crawled: usize,
    pub queue_failed: usize,
    pub message: String,
    /// URLs attempted per crawler worker role this cycle.
    pub by_role: std::collections::BTreeMap<String, usize>,
}

async fn status_snapshot(state: &AppState) -> AutoCrawlStatus {
    let counts = state
        .store
        .lock()
        .map(|s| s.queue_counts())
        .unwrap_or_default();
    let (vocab, edges) = {
        let idx = state.index.read().await;
        (idx.vocabulary_len(), idx.learned_edge_count())
    };
    let mut st = state
        .crawl_status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    st.enabled = state.auto_crawl.load(Ordering::Relaxed);
    st.light = true;
    st.adaptive_window = state.crawl_window.load(Ordering::Relaxed);
    st.queue_pending = counts.pending;
    st.queue_crawled = counts.crawled;
    st.queue_failed = counts.failed;
    st.vocabulary = vocab;
    st.learned_edges = edges;
    st.workers = state.crawler_workers.workers;
    st.new_site_workers = state.crawler_workers.new_site;
    st.main_section_workers = state.crawler_workers.main_section;
    st.misc_page_workers = state.crawler_workers.misc_page;
    st.worker_plan = crawler::role_plan(
        state.crawler_workers.workers,
        state.crawler_workers.new_site,
        state.crawler_workers.main_section,
        state.crawler_workers.misc_page,
    )
    .iter()
    .map(|r| r.key().to_string())
    .collect();
    st
}

fn clean_domain(d: &str) -> String {
    d.trim_start_matches("www.").to_lowercase()
}

/// One 24/7 light crawl cycle:
/// 1. seed the persistent frontier from external hosts linked by indexed
///    pages (new-site discovery), AND from same-host internal page links of
///    indexed pages (deep-page discovery, ranked by inbound link count),
/// 2. enqueue one rotated known page for a freshness recrawl (cursor in
///    SQLite `crawl_meta`), so the crawler runs continuously and refreshes
///    content even after discovery drains,
/// 3. claim the recrawl + a small mixed batch (capped by `max_docs`),
/// 4. fetch concurrently (robots.txt respected, short timeout), accept new
///    domains/pages or update recrawled docs by canonical URL,
/// 5. rebuild the in-memory index (BM25F + semantic + re-learned
///    vocabulary/associations), persist docs.json + SQLite and update stats.
/// Max immediate discovery rows inserted per tick.
const MAX_DISCOVERY_ROWS_PER_TICK: usize = 4000;
/// Soft cap on total pending frontier rows.
const FRONTIER_SOFT_CAP: usize = 80_000;

/// Flush discovered page/host rows in bounded chunks while the wave runs, so
/// page-by-page recursion begins before the full 500-URL wave finishes.
fn flush_discovered_rows(
    state: &Arc<AppState>,
    rows: &mut Vec<(String, String, i64, f64, String)>,
    inserted: &mut usize,
    max_rows: usize,
    frontier_cap: usize,
) {
    if rows.is_empty() {
        return;
    }
    let remaining = max_rows.saturating_sub(*inserted);
    if remaining == 0 {
        rows.clear();
        return;
    }
    let take = rows.len().min(remaining);
    let mut batch: Vec<_> = rows.drain(..take).collect();
    *inserted += take;
    block_cpu(|| {
        if let Ok(mut store) = state.store.lock() {
            let pending_now = store.queue_counts().pending;
            if pending_now < frontier_cap {
                let budget = (frontier_cap - pending_now).min(batch.len());
                batch.truncate(budget);
                let _ = store.queue_enqueue_many(&batch);
            }
        }
    });
}

pub async fn auto_crawl_tick(state: &Arc<AppState>, max_docs: usize) -> AutoCrawlReport {
    auto_crawl_tick_inner(state, max_docs, false).await
}

/// Tick entry point for the admin panel/CLI: `force` overrides an admin pause.
pub async fn auto_crawl_tick_force(
    state: &Arc<AppState>,
    max_docs: usize,
    force: bool,
) -> AutoCrawlReport {
    auto_crawl_tick_inner(state, max_docs, force).await
}

async fn auto_crawl_tick_inner(
    state: &Arc<AppState>,
    max_docs: usize,
    force: bool,
) -> AutoCrawlReport {
    let _guard = state.crawl_lock.lock().await;
    let control = state
        .store
        .lock()
        .map(|st| CrawlControl::load(&st))
        .unwrap_or_default();
    // Recover any rows left in_progress by a killed/restarted previous cycle.
    if let Ok(store) = state.store.lock() {
        let _ = store.queue_reset_in_progress();
    }
    if control.paused && !force {
        let counts = state.store.lock().map(|s| s.queue_counts()).unwrap_or_default();
        let (vocabulary, learned_edges) = {
            let idx = state.index.read().await;
            (idx.vocabulary_len(), idx.learned_edge_count())
        };
        if let Ok(mut st) = state.crawl_status.lock() {
            st.last_cycle_unix = now_unix();
            st.queue_pending = counts.pending;
            st.queue_crawled = counts.crawled;
            st.queue_failed = counts.failed;
            st.vocabulary = vocabulary;
            st.learned_edges = learned_edges;
            st.adaptive_window = state.crawl_window.load(Ordering::Relaxed);
            st.enabled = state.auto_crawl.load(Ordering::Relaxed);
        }
        return AutoCrawlReport {
            queue_pending: counts.pending,
            queue_crawled: counts.crawled,
            queue_failed: counts.failed,
            vocabulary,
            learned_edges,
            message: "crawl paused by admin".to_string(),
            ..Default::default()
        };
    }
    let max_discovery = if control.follow_discovery {
        control.max_discovery_rows.min(20_000)
    } else {
        0
    };
    let frontier_cap = if control.max_pending > 0 {
        FRONTIER_SOFT_CAP.min(control.max_pending)
    } else {
        FRONTIER_SOFT_CAP
    };

    // Worker role plan (default 64 = 20 new-site / 32 main-section / 12 misc).
    let plan = crawler::role_plan(
        state.crawler_workers.workers,
        state.crawler_workers.new_site,
        state.crawler_workers.main_section,
        state.crawler_workers.misc_page,
    );
    let workers = plan.len().max(1);
    let count_role = |role: crawler::CrawlRole| plan.iter().filter(|r| **r == role).count();
    // Keep per-tick seeding bounded even with a 500-worker pool: excessive
    // quotas flood the queue with low-value outlink candidates. Immediate
    // page-by-page discovery during fetch adds the real deep links.
    let new_site_quota = (count_role(crawler::CrawlRole::NewSite) * 4).clamp(50, 900);
    let main_quota = (count_role(crawler::CrawlRole::MainSection) * 4).clamp(80, 1200);
    let misc_quota = (count_role(crawler::CrawlRole::MiscPage) * 4).clamp(40, 600);

    let mut seeded_queue = 0usize;
    let mut seeded_pages = 0usize;
    let seed_file_sig = ["seeds/persian-sites.txt", "seeds/persian-sites-extra.txt", "seeds/persian-sites-more.txt"]
        .iter()
        .map(|p| {
            std::fs::metadata(p)
                .map(|m| format!("{}:{}", m.len(), m.modified().ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs()).unwrap_or(0)))
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("|");
    let (urgent_suggestions, pending_frontier, loaded_seed_sig) = state
        .store
        .lock()
        .map(|st| {
            (
                st.has_pending_source("user-suggest"),
                st.queue_counts().pending,
                st.meta_get("seed_file_sig").unwrap_or_default(),
            )
        })
        .unwrap_or((false, 0, String::new()));
    // Keep a healthy frontier stocked while avoiding expensive outlink scans
    // when hundreds of URLs are already waiting. Always yield to user hints.
    let skip_seeding = urgent_suggestions
        || pending_frontier >= 600
        || (control.max_pending > 0 && pending_frontier >= control.max_pending);

    // 1) Frontier seeding: compute candidates under a short read lock (no
    //    full-corpus clone on idle ticks), then enqueue in the store.
    let mut cand_hosts: Vec<(String, usize, usize, String)> = Vec::new();
    let mut page_candidates: Vec<(String, String, f64)> = Vec::new();
    let mut known_domains_set: HashSet<String> = HashSet::new();
    let mut fa_domains: HashSet<String> = HashSet::new();
    let mut seed_rows: Vec<(String, String, f64)> = Vec::new();
    if !skip_seeding {
        let idx = state.index.read().await;
        let (ch, pc, kd, fa) = block_cpu(|| {
            let docs = idx.docs();
            (
                crawler::candidate_hosts(docs),
                crawler::internal_page_candidates(docs, 2000),
                docs.iter().map(|d| clean_domain(&d.domain)).collect(),
                docs.iter()
                    .filter(|d| d.lang == "fa")
                    .map(|d| clean_domain(&d.domain))
                    .collect(),
            )
        });
        cand_hosts = ch;
        page_candidates = pc;
        known_domains_set = kd;
        fa_domains = fa;
        drop(idx);

        // Seed-file refill: load the Persian site seed list whenever the
        // frontier is running low. Already-indexed domains are skipped and
        // `queue_enqueue_batch` ignores URLs already known to the queue.
        let seed_changed = loaded_seed_sig != seed_file_sig;
        if (pending_frontier < 250
            && (control.max_pending == 0 || pending_frontier < control.max_pending))
            || seed_changed
        {
            for seed_file in ["seeds/persian-sites.txt", "seeds/persian-sites-extra.txt", "seeds/persian-sites-more.txt"] {
                if let Ok(text) = std::fs::read_to_string(seed_file) {
                    for line in text.lines() {
                        let raw = line.trim();
                        if !raw.starts_with("http") {
                            continue;
                        }
                        let Some(canon) = crawler::canonicalize_url(raw) else {
                            continue;
                        };
                        let Ok(u) = reqwest::Url::parse(&canon) else {
                            continue;
                        };
                        let host = u.host_str().unwrap_or("").trim_start_matches("www.").to_lowercase();
                        if host.is_empty() || known_domains_set.contains(&host) {
                            continue;
                        }
                        let priority = if host.ends_with(".ir") { 1200.0 } else { 1000.0 };
                        seed_rows.push((canon, host, priority));
                    }
                }
            }
            if !seed_rows.is_empty() {
                if let Ok(mut store) = state.store.lock() {
                    if let Ok(n) = store.queue_enqueue_batch(&seed_rows) {
                        seeded_queue += n;
                    }
                    if seed_changed {
                        store.meta_set("seed_file_sig", &seed_file_sig);
                    }
                }
            } else if seed_changed {
                if let Ok(store) = state.store.lock() {
                    store.meta_set("seed_file_sig", &seed_file_sig);
                }
            }
        }
    }

    if !skip_seeding {
        // Demand-driven seeding: read the small inputs under a short lock,
        // then compute candidates/priorities outside the SQLite mutex and
        // insert the final batches transactionally. Doing thousands of
        // individual queue/seen writes while holding the mutex stalled
        // `/health` (via `store.lock()`) for tens of seconds every tick.
        let (gap_q, domain_stats, stale_domains) = state
            .store
            .lock()
            .map(|store| {
                (
                    store.gap_queries(40),
                    store.domain_stats_all(),
                    store.stale_domains(6),
                )
            })
            .unwrap_or_default();
        let gaps = crawler::gap_terms(&gap_q, 48);
        let mut candidates: Vec<(String, usize, usize, String, f64)> = cand_hosts
            .into_iter()
            .filter_map(|(host, pl, tl, home)| {
                let dom = clean_domain(&host);
                let demand = crawler::demand_boost(&home, &gaps)
                    + crawler::demand_boost(&host, &gaps) * 0.5;
                if crawler::skip_stale_seed(&dom, &stale_domains, demand) {
                    return None;
                }
                let prod = domain_stats
                    .get(&dom)
                    .map(|s| crawler::productivity_boost(s.productivity))
                    .unwrap_or(0.0);
                Some((host, pl, tl, home, demand + prod))
            })
            .collect();
        candidates.sort_by(|a, b| {
            b.4.partial_cmp(&a.4)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| b.2.cmp(&a.2))
                .then_with(|| a.0.cmp(&b.0))
        });
        for (url, dom, priority) in page_candidates.iter_mut() {
            let d = clean_domain(dom);
            let demand = crawler::demand_boost(url, &gaps);
            *priority += demand;
            if fa_domains.contains(&d) {
                *priority += 800.0;
            } else if d.ends_with(".ir") {
                *priority += 500.0;
            }
            if let Some(st) = domain_stats.get(&d) {
                *priority += crawler::productivity_boost(st.productivity) * 0.6;
            }
        }
        page_candidates.retain(|(url, dom, _)| {
            let demand = crawler::demand_boost(url, &gaps);
            !crawler::skip_stale_seed(&clean_domain(dom), &stale_domains, demand)
        });
        page_candidates.sort_by(|a, b| {
            b.2.partial_cmp(&a.2)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        let page_candidates = crawler::round_robin_by_domain(page_candidates, 8, 2000);
        let mut new_rows: Vec<(String, String, i64, f64, String)> = Vec::new();
        for (host, pages_linking, total_links, homepage, demand) in
            candidates.into_iter().take(new_site_quota.max(1))
        {
            let mut priority = (pages_linking as f64) * 100.0 + (total_links as f64) + demand;
            if clean_domain(&host).ends_with(".ir") {
                priority += 10_000.0;
            }
            new_rows.push((homepage, host, 0, priority, "outlink".to_string()));
        }
        let mut page_rows: Vec<(String, String, i64, f64, String)> = Vec::new();
        let (mut main_taken, mut misc_taken) = (0usize, 0usize);
        for (url, dom, priority) in page_candidates {
            let role = crawler::classify_role(&url, "page");
            let allow = match role {
                crawler::CrawlRole::MainSection => main_taken < main_quota,
                crawler::CrawlRole::MiscPage => misc_taken < misc_quota,
                crawler::CrawlRole::NewSite => false,
            };
            if !allow {
                continue;
            }
            page_rows.push((url, dom, 1, priority, "page".to_string()));
            match role {
                crawler::CrawlRole::MainSection => main_taken += 1,
                crawler::CrawlRole::MiscPage => misc_taken += 1,
                _ => {}
            }
        }
        block_cpu(|| {
            if let Ok(mut store) = state.store.lock() {
                seeded_queue += store
                    .queue_enqueue_many_with_seen(&new_rows)
                    .unwrap_or(0);
                seeded_pages += store
                    .queue_enqueue_many_with_seen(&page_rows)
                    .unwrap_or(0);
            }
        });
    }

    // 1b) Recrawl rotation (always active, even while the frontier is full):
    //     prefer pages whose adaptive HTTP-cache schedule is due; otherwise
    //     rotate through the corpus with the persisted cursor.
    if control.recrawl_enabled {
        let (due, cursor) = block_cpu(|| {
            state
                .store
                .lock()
                .map(|st| {
                    (
                        st.http_due_recrawls(32),
                        st.meta_get("recrawl_cursor")
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(0),
                    )
                })
                .unwrap_or_default()
        });
        let mut pick: Option<(String, String)> = None;
        let mut next_cursor: Option<usize> = None;
        {
            let idx = state.index.read().await;
            block_cpu(|| {
                let docs = idx.docs();
                if !docs.is_empty() {
                    for u in &due {
                        if let Some(d) = docs.iter().find(|d| {
                            crawler::canonicalize_url(&d.url).as_deref() == Some(u.as_str())
                                || &d.url == u
                        }) {
                            pick = Some((d.url.clone(), clean_domain(&d.domain)));
                            break;
                        }
                    }
                    if pick.is_none() {
                        let pos = cursor % docs.len();
                        let d = &docs[pos];
                        pick = Some((d.url.clone(), clean_domain(&d.domain)));
                        next_cursor = Some((pos + 1) % docs.len());
                    }
                }
            });
        }
        if let Some((url, dom)) = pick {
            if let Some(canon) = crawler::canonicalize_url(&url) {
                block_cpu(|| {
                    if let Ok(store) = state.store.lock() {
                        let priority = if next_cursor.is_some() { 1.0 } else { 1.5 };
                        let _ = store.queue_requeue(&canon, &dom, 2, priority, "recrawl");
                        if let Some(nc) = next_cursor {
                            store.meta_set("recrawl_cursor", &nc.to_string());
                        }
                    }
                });
            }
        }
    }

    // 2) Claim: user suggestions first, one freshness recrawl, then the
    //    remaining parallel frontier batch (up to the worker pool size).
    let batch = {
        let Ok(mut store) = state.store.lock() else {
            return AutoCrawlReport {
                seeded_queue,
                seeded_pages,
                message: "store unavailable".to_string(),
                ..Default::default()
            };
        };
        // Retry a bounded number of previously failed transient URLs
        // (timeouts/5xx/resets) each tick; they get lower priority so fresh
        // seeds still go first.
        let _ = store.queue_requeue_retryable(4, 500);
        let allow = &control.allow_domains;
        let block = &control.block_domains;
        let mut batch = store
            .queue_claim_source_policy("user-suggest", 3, allow, block)
            .unwrap_or_default();
        if control.recrawl_enabled {
            batch.extend(
                store
                    .queue_claim_source_policy("recrawl", 1, allow, block)
                    .unwrap_or_default(),
            );
        }
        let pool = workers.min(max_docs.max(1));
        let remaining = pool.saturating_sub(batch.len());
        if remaining > 0 {
            // Distinct-site wave claim: one URL per domain first so the wave
            // hits up to ~500 different Persian sites simultaneously. The
            // allow/block policy is applied inside SQL so filtered rows are
            // never claimed.
            batch.extend(
                store
                    .queue_next_wave_policy(remaining, allow, block)
                    .unwrap_or_default(),
            );
        }
        batch
    };
    // Assign claimed URLs to worker roles honoring the configured pool split,
    // then interleave by site (Wave-500 ordering) so even mixed sources put
    // as many distinct sites as possible in the first in-flight window.
    let wave_lanes = workers.min(max_docs.max(1)).max(1);
    let jobs: Vec<(QueueItem, crawler::CrawlRole)> = crate::wave::wave_order(
        crawler::assign_role_batch(batch, &plan),
        |(item, _)| crate::wave::site_key(&item.domain),
        wave_lanes,
    );
    let mut by_role: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    for (_, role) in &jobs {
        *by_role.entry(role.key().to_string()).or_insert(0) += 1;
    }
    let attempted = jobs.len();
    let counts = state
        .store
        .lock()
        .map(|s| s.queue_counts())
        .unwrap_or_default();
    let (vocabulary, learned_edges) = {
        let idx = state.index.read().await;
        (idx.vocabulary_len(), idx.learned_edge_count())
    };
    if jobs.is_empty() {
        let message = if counts.pending == 0 {
            "crawler idle: no pending frontier items".to_string()
        } else {
            "no pending queue items".to_string()
        };
        if let Ok(mut st) = state.crawl_status.lock() {
            st.cycles += 1;
            st.last_cycle_unix = now_unix();
            st.queue_pending = counts.pending;
            st.queue_crawled = counts.crawled;
            st.queue_failed = counts.failed;
            st.vocabulary = vocabulary;
            st.learned_edges = learned_edges;
            st.workers = state.crawler_workers.workers;
            st.new_site_workers = state.crawler_workers.new_site;
            st.main_section_workers = state.crawler_workers.main_section;
            st.misc_page_workers = state.crawler_workers.misc_page;
            st.worker_plan = plan.iter().map(|r| r.key().to_string()).collect();
            st.adaptive_window = state.crawl_window.load(Ordering::Relaxed);
            st.light = true;
            st.enabled = state.auto_crawl.load(Ordering::Relaxed);
        }
        return AutoCrawlReport {
            seeded_queue,
            seeded_pages,
            attempted: 0,
            vocabulary,
            learned_edges,
            queue_pending: counts.pending,
            queue_crawled: counts.crawled,
            queue_failed: counts.failed,
            message,
            ..Default::default()
        };
    }

    // Clone the corpus only when there is actually fetched work to merge.
    let mut docs: Vec<Doc> = {
        let idx = state.index.read().await;
        block_cpu(|| idx.docs().to_vec())
    };
    let next_id = docs.iter().map(|d| d.id + 1).max().unwrap_or(0);
    let mut added_docs_count = 0usize;
    let mut added_pages = 0usize;
    let mut added_domains: Vec<String> = Vec::new();
    let mut changed_urls: HashSet<String> = HashSet::new();
    let mut recrawled = 0usize;
    let mut failed = 0usize;
    let mut dirty = false;
    let mut shown_fail = 0usize;
    // Immediate page-by-page + new-site discovery rows from accepted pages.
    let mut discovered_rows: Vec<(String, String, i64, f64, String)> = Vec::new();
    let mut discovered_total = 0usize;
    let mut discovered_seen: HashSet<String> = HashSet::new();

    {
        // Use the exact same client configuration as the standalone
        // crawler (`begard crawl`), which has proven reliable on slow
        // Persian hosts; rebuilding a different client here caused live
        // sites to fail immediately with opaque 'error sending request'.
        let client = crawler::http_client();
        let mut set: JoinSet<(QueueItem, Result<Doc, String>)> = JoinSet::new();
        let mut pending_jobs: std::collections::VecDeque<(QueueItem, crawler::CrawlRole)> =
            jobs.into_iter().collect();
        // Congestion-adaptive sliding window over the 500-lane wave: keep an
        // in-flight target that ramps toward wave_lanes (500) on healthy
        // completions and backs off on connect timeouts, refilling instantly
        // whenever any request completes (no barrier / head-of-line block).
        let lanes = wave_lanes.max(1);
        let max_window = if control.window_override > 0 {
            control.window_override.clamp(1, lanes)
        } else {
            lanes
        };
        let mut adaptive = crate::wave::AdaptiveWindow::new(
            16.min(max_window),
            max_window,
            state.crawl_window.load(Ordering::Relaxed).min(max_window),
        );
        let spawn_one = |set: &mut JoinSet<(QueueItem, Result<Doc, String>)>,
                         job: (QueueItem, crawler::CrawlRole),
                         c: reqwest::Client| {
            let (item, _role) = job;
            let it = item.clone();
            let url = item.url.clone();
            set.spawn(async move {
                let res = match tokio::time::timeout(
                    Duration::from_secs(20),
                    crawler::crawl_url(&c, &url, 0),
                )
                .await
                {
                    Ok(r) => r,
                    Err(_) => Err(format!("timeout: {url}")),
                };
                (it, res)
            });
        };
        for _ in 0..adaptive.window() {
            let Some(job) = pending_jobs.pop_front() else {
                break;
            };
            spawn_one(&mut set, job, client.clone());
        }
        let mut known_domains: HashSet<String> =
            docs.iter().map(|d| clean_domain(&d.domain)).collect();
        let mut known_urls: HashSet<String> = docs
            .iter()
            .map(|d| crawler::canonicalize_url(&d.url).unwrap_or_else(|| d.url.clone()))
            .collect();
        while let Some(joined) = set.join_next().await {
            let mut net_signal: Option<bool> = None;
            match joined {
                Ok((item, Ok(doc))) => {
                    net_signal = Some(true);
                    let dom = clean_domain(&doc.domain);
                    let canon = crawler::canonicalize_url(&doc.url)
                        .unwrap_or_else(|| doc.url.clone());
                    // Collect immediate page-by-page / new-site links before
                    // the doc is moved into the corpus. Only enqueue them if
                    // this fetch is accepted as a real page below.
                    let (disc_internal, disc_external) =
                        if max_discovery > 0
                            && discovered_total + discovered_rows.len() < max_discovery
                        {
                            crawler::discover_frontier_links(
                                &doc,
                                &known_urls,
                                &known_domains,
                                &item.url,
                                20,
                                4,
                            )
                        } else {
                            (Vec::new(), Vec::new())
                        };
                    let hash = crawl_policy::content_hash(&doc.body) as i64;
                    let old_cache = state
                        .store
                        .lock()
                        .ok()
                        .and_then(|s| s.http_cache_get(&canon));
                    let body_changed = old_cache
                        .as_ref()
                        .map_or(true, |c| c.content_hash != hash);
                    let success;
                    let mut fail_reason = String::new();
                    if item.source == "recrawl" {
                        let pos = docs.iter().position(|d| {
                            crawler::canonicalize_url(&d.url)
                                .unwrap_or_else(|| d.url.clone())
                                == canon
                                || d.url == doc.url
                        });
                        if let Some(p) = pos {
                            let meta_changed = docs[p].title != doc.title
                                || docs[p].meta_desc != doc.meta_desc
                                || docs[p].headings != doc.headings
                                || docs[p].published_at != doc.published_at;
                            if body_changed || meta_changed {
                                let mut d = doc;
                                d.id = docs[p].id;
                                docs[p] = d;
                                dirty = true;
                                changed_urls.insert(canon.clone());
                            }
                            recrawled += 1;
                            success = true;
                        } else {
                            failed += 1;
                            success = false;
                            fail_reason = "recrawl target no longer in corpus".into();
                        }
                    } else if item.source == "page" {
                        let item_dom = clean_domain(&item.domain);
                        let accepted = !dom.is_empty()
                            && dom == item_dom
                            && !known_urls.contains(&canon)
                            && !doc.title.trim().is_empty()
                            && !doc.body.trim().is_empty();
                        if accepted {
                            known_urls.insert(canon.clone());
                            let mut d = doc;
                            d.id = next_id + added_docs_count;
                            docs.push(d);
                            added_docs_count += 1;
                            added_pages += 1;
                            dirty = true;
                            changed_urls.insert(canon.clone());
                            success = true;
                        } else {
                            failed += 1;
                            success = false;
                            fail_reason = if dom != item_dom {
                                "redirected off requested domain"
                            } else if known_urls.contains(&canon) {
                                "duplicate URL"
                            } else {
                                "empty/unusable page"
                            }
                            .into();
                        }
                    } else if item.source == "user-suggest" {
                        // User suggestions may point at a brand-new site, a new
                        // page on an indexed site, or a URL we already know.
                        // Always upsert instead of rejecting known domains.
                        if known_urls.contains(&canon) {
                            if let Some(p) = docs.iter().position(|d| {
                                crawler::canonicalize_url(&d.url)
                                    .unwrap_or_else(|| d.url.clone())
                                    == canon
                            }) {
                                let mut d = doc;
                                d.id = docs[p].id;
                                docs[p] = d;
                                recrawled += 1;
                                dirty = true;
                                changed_urls.insert(canon.clone());
                                success = true;
                            } else {
                                failed += 1;
                                success = false;
                                fail_reason = "suggestion target missing".into();
                            }
                        } else if !dom.is_empty()
                            && !doc.title.trim().is_empty()
                            && !doc.body.trim().is_empty()
                        {
                            known_urls.insert(canon.clone());
                            if !known_domains.contains(&dom) {
                                known_domains.insert(dom.clone());
                                added_domains.push(dom.clone());
                            }
                            let mut d = doc;
                            d.id = next_id + added_docs_count;
                            docs.push(d);
                            added_docs_count += 1;
                            added_pages += 1;
                            dirty = true;
                            changed_urls.insert(canon.clone());
                            success = true;
                        } else {
                            failed += 1;
                            success = false;
                        }
                    } else {
                        // New-site homepage (`outlink` / `seed`) or other queued URL.
                        let accepted = !dom.is_empty()
                            && !known_domains.contains(&dom)
                            && !doc.title.trim().is_empty();
                        if accepted {
                            known_domains.insert(dom.clone());
                            known_urls.insert(canon.clone());
                            added_domains.push(dom);
                            let mut d = doc;
                            d.id = next_id + added_docs_count;
                            docs.push(d);
                            added_docs_count += 1;
                            dirty = true;
                            changed_urls.insert(canon.clone());
                            success = true;
                        } else {
                            failed += 1;
                            success = false;
                            fail_reason = if dom.is_empty() {
                                "missing domain".into()
                            } else if known_domains.contains(&dom) {
                                "domain already indexed".into()
                            } else {
                                "empty title".into()
                            };
                        }
                    }
                    if !success && shown_fail < 6 {
                        shown_fail += 1;
                        eprintln!("crawl-fail {}: {}", item.url, fail_reason);
                    }
                    if success {
                        if let Ok(store) = state.store.lock() {
                            let _ = store.http_cache_put(
                                &canon,
                                "",
                                "",
                                hash,
                                200,
                                body_changed || item.source != "recrawl",
                            );
                        }
                        // Page-by-page recursion: queue same-host unindexed
                        // links (depth+1) and new external homepages so the
                        // entire site is walked page by page across waves.
                        let base_depth = item.depth + 1;
                        for (url, d) in disc_internal {
                            if discovered_total + discovered_rows.len() >= max_discovery {
                                break;
                            }
                            if !discovered_seen.insert(url.clone()) {
                                continue;
                            }
                            let path = reqwest::Url::parse(&url)
                                .map(|u| u.path().to_lowercase())
                                .unwrap_or_default();
                            // Deep pages of an already-indexed Persian site are
                            // the core of page-by-page indexing: rank them above
                            // fresh seed homepages so they are claimed in the
                            // very next wave rather than starving behind seeds.
                            let mut pr = 1350.0;
                            if crawler::is_main_section_path(&path) {
                                pr += 250.0;
                            }
                            if crawler::is_pagination_path(&path) {
                                pr -= 60.0;
                            }
                            if path.contains("/news")
                                || path.contains("/blog")
                                || path.contains("/اخبار")
                            {
                                pr += 60.0;
                            }
                            pr = (pr - (item.depth as f64) * 8.0).max(300.0);
                            discovered_rows.push((url, d, base_depth, pr, "page".to_string()));
                        }
                        for (home, host) in disc_external {
                            if discovered_total + discovered_rows.len() >= max_discovery {
                                break;
                            }
                            if !discovered_seen.insert(home.clone()) {
                                continue;
                            }
                            let pr = if host.ends_with(".ir") { 2600.0 } else { 1500.0 };
                            discovered_rows.push((home, host, 0, pr, "outlink".to_string()));
                        }
                    }
                    block_cpu(|| {
                        if let Ok(store) = state.store.lock() {
                            let _ = store.queue_finish_error(
                                &item.url,
                                success,
                                if success { "" } else { &fail_reason },
                            );
                            if item.source != "recrawl" {
                                let _ = store.domain_stat_record(
                                    &clean_domain(&item.domain),
                                    if success { 1 } else { 0 },
                                );
                            }
                        }
                    });
                }
                Ok((item, Err(err))) => {
                    failed += 1;
                    let lower = err.to_lowercase();
                    if lower.contains("timed out") || lower.contains("timeout") {
                        net_signal = Some(false);
                    }
                    if shown_fail < 6 {
                        shown_fail += 1;
                        eprintln!("crawl-fail {}: {}", item.url, err);
                    }
                    block_cpu(|| {
                        if let Ok(store) = state.store.lock() {
                            let _ = store.queue_finish_error(&item.url, false, &err);
                            if item.source != "recrawl" {
                                let _ = store.domain_stat_record(&clean_domain(&item.domain), 0);
                            }
                        }
                    });
                }
                Err(_) => failed += 1,
            }
            if let Some(ok) = net_signal {
                if ok {
                    adaptive.on_success();
                } else {
                    adaptive.on_timeout();
                }
                state
                    .crawl_window
                    .store(adaptive.window(), Ordering::Relaxed);
            }
            // Chunked discovery flush: start page-by-page recursion while the
            // wave is still running instead of waiting for all 500 URLs.
            if discovered_rows.len() >= 128 {
                flush_discovered_rows(
                    state,
                    &mut discovered_rows,
                    &mut discovered_total,
                    max_discovery,
                    frontier_cap,
                );
            }
            // Adaptive sliding-window refill: top up to the current window as
            // soon as any in-flight fetch completes.
            let want = adaptive.window().min(lanes);
            while set.len() < want {
                let Some(job) = pending_jobs.pop_front() else {
                    break;
                };
                spawn_one(&mut set, job, client.clone());
            }
        }
        state
            .crawl_window
            .store(adaptive.window(), Ordering::Relaxed);
        flush_discovered_rows(
            state,
            &mut discovered_rows,
            &mut discovered_total,
            max_discovery,
            frontier_cap,
        );
    }

    // 3) Index + persist (rebuild also re-learns vocabulary/edges).
    if dirty {
        // Full rebuild runs outside `persist_lock` and off the Tokio worker
        // pool: indexing 30k docs is CPU-bound and must not freeze HTTP
        // handlers (including `/health`) while it runs.
        let mut new_index = block_cpu(|| Index::from_docs(docs));
        let _persist = state.persist_lock.lock().await;
        // Pick up any documents appended to the live index while this tick's
        // rebuild was running (e.g. AI-sort relevance rescue) so they are
        // never overwritten by this older snapshot.
        let extra_docs = {
            let idx = state.index.read().await;
            block_cpu(|| search_rescue::missing_docs(new_index.docs(), idx.docs()))
        };
        let extra_added: Vec<Doc> = if extra_docs.is_empty() {
            Vec::new()
        } else {
            let before = new_index.len();
            new_index.add_docs(extra_docs);
            new_index.docs()[before..].to_vec()
        };
        // Compact single-line docs.json + incremental SQLite upsert of only
        // the changed documents.
        if let Err(e) = block_cpu(|| write_docs_json(&state.data_dir, new_index.docs())) {
            eprintln!("auto-crawl: save failed: {e}");
        }
        let mut changed_docs: Vec<Doc> = block_cpu(|| {
            new_index
                .docs()
                .iter()
                .filter(|d| {
                    changed_urls.contains(
                        &crawler::canonicalize_url(&d.url).unwrap_or_else(|| d.url.clone()),
                    )
                })
                .cloned()
                .collect()
        });
        changed_docs.extend(extra_added);
        {
            block_cpu(|| {
                if let Ok(mut store) = state.store.lock() {
                    let _ = store.upsert_docs(&changed_docs);
                    let _ = store.save_model(new_index.learned_model());
                    store.wal_checkpoint();
                }
            });
            replace_index(state, new_index).await;
            let _ = tokio::task::spawn_blocking(trim_allocator).await;
        }
        if let Ok(mut seen) = state.last_seen.lock() {
            *seen = file_stamp(&state.data_dir);
        }
    }

    // 4) Telemetry.
    let counts = state
        .store
        .lock()
        .map(|s| s.queue_counts())
        .unwrap_or_default();
    let (vocabulary, learned_edges) = {
        let idx = state.index.read().await;
        (idx.vocabulary_len(), idx.learned_edge_count())
    };
    {
        if let Ok(mut st) = state.crawl_status.lock() {
            st.cycles += 1;
            st.added_total += added_docs_count;
            st.pages_added_total += added_pages;
            st.recrawled_total += recrawled;
            st.failed_total += failed;
            st.last_added = added_docs_count;
            st.last_pages = added_pages;
            st.last_recrawled = recrawled;
            st.last_failed = failed;
            st.last_cycle_unix = now_unix();
            st.last_error = None;
            st.queue_pending = counts.pending;
            st.queue_crawled = counts.crawled;
            st.queue_failed = counts.failed;
            st.vocabulary = vocabulary;
            st.learned_edges = learned_edges;
            st.last_by_role = by_role.clone();
            st.workers = state.crawler_workers.workers;
            st.new_site_workers = state.crawler_workers.new_site;
            st.main_section_workers = state.crawler_workers.main_section;
            st.misc_page_workers = state.crawler_workers.misc_page;
            st.worker_plan = plan.iter().map(|r| r.key().to_string()).collect();
            st.adaptive_window = state.crawl_window.load(Ordering::Relaxed);
            st.light = true;
            st.enabled = state.auto_crawl.load(Ordering::Relaxed);
        }
    }
    trim_allocator();
    let message = format!(
        "crawled {attempted}: {added_docs_count} new docs ({added_pages} pages, {} new domains), {recrawled} recrawled, {failed} failed",
        added_domains.len()
    );
    AutoCrawlReport {
        seeded_queue,
        seeded_pages,
        attempted,
        added_docs: added_docs_count,
        added_pages,
        added_domains,
        recrawled,
        failed,
        vocabulary,
        learned_edges,
        queue_pending: counts.pending,
        queue_crawled: counts.crawled,
        queue_failed: counts.failed,
        by_role,
        message,
    }
}

/// Queue priority for URLs discovered through keyless web-search discovery
/// (higher climbs sooner; above page recursion 1350-1660 and seeds 1000-1200,
/// below user-suggest handling which is claimed first by source).
pub const DISCOVERY_RESULT_PRIORITY: f64 = 1800.0;

/// Result of one web-search discovery cycle (background or manual).
#[derive(Debug, Clone, Serialize, Default)]
pub struct WebDiscoveryReport {
    pub ran: bool,
    pub query: String,
    pub results: usize,
    pub queued: usize,
    pub error: Option<String>,
    pub skipped: Option<String>,
}

/// Run one keyless web-search discovery cycle if due. `force` (the admin
/// "run now" action) ignores the on/off toggle, pause state and the per-query
/// throttle interval, while still honoring the daily quota. No API keys are
/// needed: the `ddgs` library queries public search engines. Accepted URLs are
/// queued as high-priority `web-discovery` rows for the regular
/// crawler/indexer pipeline.
pub async fn web_discovery_cycle(state: &Arc<AppState>, force: bool) -> WebDiscoveryReport {
    let _guard = state.discovery_lock.lock().await;
    let control = state
        .store
        .lock()
        .map(|st| CrawlControl::load(&st))
        .unwrap_or_default();
    if !control.discovery_enabled && !force {
        return WebDiscoveryReport {
            skipped: Some("disabled".into()),
            ..Default::default()
        };
    }
    if control.paused && !force {
        return WebDiscoveryReport {
            skipped: Some("paused".into()),
            ..Default::default()
        };
    }
    let cfg = DiscoveryConfig::from_env();
    let now = now_unix();
    let begin = {
        let Ok(store) = state.store.lock() else {
            return WebDiscoveryReport {
                skipped: Some("store unavailable".into()),
                ..Default::default()
            };
        };
        if force {
            // Manual admin action ignores the per-query throttle interval but
            // keeps the daily quota intact.
            store.meta_set(web_discovery::META_LAST_ATTEMPT, "0");
        }
        web_discovery::begin(&store, &cfg, now)
    };
    let query = match begin {
        web_discovery::Begin::Run(q) => q,
        web_discovery::Begin::Skip(reason) => {
            return WebDiscoveryReport {
                skipped: Some(reason),
                ..Default::default()
            };
        }
    };
    let res = web_discovery::search_web(
        &cfg,
        &query,
        &control.allow_domains,
        &control.block_domains,
        true,
    )
    .await;
    match res {
        Ok(items) => {
            let mut queued = 0usize;
            let mut store_error: Option<String> = None;
            if let Ok(store) = state.store.lock() {
                for item in &items {
                    match store.queue_admin_add(
                        &item.url,
                        &item.domain,
                        0,
                        DISCOVERY_RESULT_PRIORITY,
                        "web-discovery",
                        false,
                    ) {
                        Ok(true) => queued += 1,
                        Ok(false) => {}
                        Err(e) => {
                            eprintln!("web-discovery: enqueue failed {}: {e}", item.url);
                        }
                    }
                }
                web_discovery::finish(&store, items.len(), queued, None, now_unix());
                store.audit_log(
                    "discovery",
                    "web-discovery",
                    &format!(
                        "query={:?} results={} queued={}",
                        query,
                        items.len(),
                        queued
                    ),
                );
            } else {
                store_error = Some("store unavailable".into());
            }
            WebDiscoveryReport {
                ran: true,
                query,
                results: items.len(),
                queued,
                error: store_error,
                skipped: None,
            }
        }
        Err(err) => {
            if let Ok(store) = state.store.lock() {
                web_discovery::finish(&store, 0, 0, Some(&err), now_unix());
                store.audit_log(
                    "discovery",
                    "web-discovery",
                    &format!("query={:?} error={err}", query),
                );
            }
            WebDiscoveryReport {
                ran: true,
                query,
                error: Some(err),
                ..Default::default()
            }
        }
    }
}

/// Start the continuous 24/7 automatic web crawler + word learner. Each tick
/// refreshes one known page and advances a small frontier batch; disabled with
/// `--no-auto-crawl` / env `BEGARD_AUTO_CRAWL=0`.
pub fn start_auto_crawler(state: Arc<AppState>, interval_secs: u64, batch: usize) {
    tokio::spawn(async move {
        // The loop ticks every second and reads the persisted CrawlControl, so
        // pause/resume, auto on/off, interval and batch take effect live from
        // the admin web panel, CLI or TUI without restarting the server.
        let mut last_run = tokio::time::Instant::now();
        let mut last_discovery_poll = tokio::time::Instant::now() - Duration::from_secs(60);
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if !state.auto_crawl.load(Ordering::Relaxed) {
                continue;
            }
            let control = state
                .store
                .lock()
                .map(|st| CrawlControl::load(&st))
                .unwrap_or_default();
            if !control.auto_enabled || control.paused {
                continue;
            }
            // Keyless web-search discovery (ddgs library, no API keys) runs as
            // its own throttled task so a slow search engine never blocks the
            // crawl wave. The module enforces the interval + daily query cap.
            if control.discovery_enabled
                && last_discovery_poll.elapsed() >= Duration::from_secs(5)
            {
                last_discovery_poll = tokio::time::Instant::now();
                let dstate = state.clone();
                tokio::spawn(async move {
                    let started = std::time::Instant::now();
                    dstate.agents.mark_start("discovery");
                    let rep = web_discovery_cycle(&dstate, false).await;
                    if rep.ran {
                        eprintln!(
                            "web-discovery: query={:?} results={} queued={} error={:?}",
                            rep.query, rep.results, rep.queued, rep.error
                        );
                    }
                    dstate.agents.mark_finish(
                        "discovery",
                        started.elapsed().as_millis() as u64,
                        format!(
                            "query={:?} results={} queued={}",
                            rep.query, rep.results, rep.queued
                        ),
                        rep.error.clone(),
                    );
                });
            }
            let secs = if control.interval_secs > 0 {
                control.interval_secs
            } else {
                interval_secs
            }
            .max(5);
            if last_run.elapsed() < Duration::from_secs(secs) {
                continue;
            }
            last_run = tokio::time::Instant::now();
            let eff_batch = if control.batch > 0 {
                control.batch
            } else {
                batch
            }
            .clamp(1, 1024);
            let started = std::time::Instant::now();
            state.agents.mark_start("crawler");
            let report = auto_crawl_tick(&state, eff_batch).await;
            state.agents.mark_finish(
                "crawler",
                started.elapsed().as_millis() as u64,
                format!(
                    "+{} docs ({} pages) recrawled {} failed {} | queue pending {}",
                    report.added_docs,
                    report.added_pages,
                    report.recrawled,
                    report.failed,
                    report.queue_pending
                ),
                None,
            );
            if report.added_docs > 0 || report.recrawled > 0 || report.failed > 0 {
                eprintln!(
                    "light-crawl: +{} docs ({} pages) recrawled {} failed {} | queue pending {} | vocab {} edges {}",
                    report.added_docs,
                    report.added_pages,
                    report.recrawled,
                    report.failed,
                    report.queue_pending,
                    report.vocabulary,
                    report.learned_edges
                );
            }
        }
    });
}

/// One sorter-agent + auto-lexicon cycle. Returns a JSON-serializable report.
#[derive(Debug, Clone, Serialize, Default)]
pub struct SorterTickReport {
    pub requested_words: usize,
    pub agent_entries: usize,
    pub translated: usize,
    pub added: usize,
    pub sites_enriched: usize,
    pub lexicon_entries: usize,
    pub topics_sites: usize,
    pub words: Vec<serde_json::Value>,
    pub errors: Vec<String>,
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Run one enrichment cycle: unknown corpus words -> translation / sorter
/// agent lexicon growth -> persist lexicon -> rebuild + agent-enrich site
/// topics -> persist topics.json -> swap lexicon into live index.
pub async fn sorter_tick(
    state: &Arc<AppState>,
    batch: usize,
    explicit_words: Option<Vec<String>>,
    max_sites: usize,
) -> SorterTickReport {
    let tick_started = std::time::Instant::now();
    state.agents.mark_start("sorter");
    if let Ok(mut st) = state.sorter_status.lock() {
        st.running = true;
    }
    let batch = batch.clamp(1, 32);
    let (lexicon_snapshot, learned_candidates, docs_for_titles) = {
        let idx = state.index.read().await;
        block_cpu(|| {
            let lex = idx.lexicon().clone();
            let words = match &explicit_words {
                Some(w) if !w.is_empty() => w.clone(),
                _ => lex.unknown_terms(idx.learned_model(), Some(idx.docs()), batch),
            };
            // Minimal clones needed after dropping the read lock.
            let docs_for_titles: Vec<(String, String, String)> = idx
                .docs()
                .iter()
                .map(|d| (d.domain.clone(), d.url.clone(), d.title.clone()))
                .collect();
            (lex.clone(), words, docs_for_titles)
        })
    };
    let mut lexicon = lexicon_snapshot;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(5))
        .user_agent("BegardAutoLexicon/1.0")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    // Apply live admin optional flags: the sorter agent (LLM enrichment) can
    // be toggled on/off without a restart; keyless translation stays under
    // the auto-lexicon startup/default setting when the agent flag is off.
    let control = state.control_snapshot();
    let mut sorter_cfg = state.sorter.config.clone();
    if let Some(v) = control.sorter_agent {
        sorter_cfg.enabled = v;
        if !v {
            sorter_cfg.auto_lexicon = false;
        }
    }
    let live_sorter = SorterAgent::new(sorter_cfg);
    let report: WordCycleReport = live_sorter
        .grow_words_cycle(&mut lexicon, &learned_candidates, &client)
        .await;
    let save_err = lexicon.save_if_dirty().err();
    {
        let mut idx = write_index(state).await;
        idx.set_lexicon(lexicon.clone());
    }
    // Rebuild site topics from the current corpus + grown lexicon and keep
    // prior agent summaries.
    let fresh = {
        let idx = state.index.read().await;
        block_cpu(|| topics::build_site_topics(idx.docs(), &lexicon))
    };
    let prev = {
        let t = state.topics.read().await;
        t.clone()
    };
    let merged = topics::merge_profiles(fresh, &prev);
    let mut sites_enriched = 0usize;
    // Pick the largest sites that don't yet have an agent summary.
    let mut candidates: Vec<(String, usize, Vec<String>)> = Vec::new();
    let max_sites = max_sites.min(8);
    {
        let mut site_pages: HashMap<String, usize> = HashMap::new();
        let mut site_titles: HashMap<String, Vec<String>> = HashMap::new();
        for (dom, _url, title) in &docs_for_titles {
            let d = dom.trim_start_matches("www.").to_lowercase();
            *site_pages.entry(d.clone()).or_insert(0) += 1;
            if site_titles.get(&d).map(|v| v.len()).unwrap_or(0) < 12 && !title.is_empty() {
                site_titles.entry(d).or_default().push(title.clone());
            }
        }
        let mut list: Vec<(String, usize)> = site_pages.into_iter().collect();
        list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        if max_sites == 0 {
            list.clear();
        }
        for (dom, count) in list.into_iter().take(max_sites) {
            let has_summary = merged
                .sites
                .get(&dom)
                .map(|p| !p.summary.is_empty())
                .unwrap_or(false);
            if has_summary {
                continue;
            }
            let titles = site_titles.remove(&dom).unwrap_or_default();
            candidates.push((dom, count, titles));
            if candidates.len() >= max_sites {
                break;
            }
        }
    }
    if live_sorter.enabled() {
        let mut updated_topics = merged.clone();
        for (dom, _count, titles) in candidates {
            let keywords = merged
                .sites
                .get(&dom)
                .map(|p| p.keywords.clone())
                .unwrap_or_default();
            match live_sorter.enrich_site(&dom, &titles, &keywords).await {
                Ok(site) => {
                    let topics_list = topics::labels_to_topics(&site.topics);
                    let profile = SiteTopicProfile {
                        domain: dom.clone(),
                        pages: merged.sites.get(&dom).map(|p| p.pages).unwrap_or(0),
                        topics: if topics_list.is_empty() {
                            merged.sites.get(&dom).map(|p| p.topics.clone()).unwrap_or_default()
                        } else {
                            topics_list
                        },
                        keywords: if site.keywords.is_empty() {
                            merged.sites.get(&dom).map(|p| p.keywords.clone()).unwrap_or_default()
                        } else {
                            site.keywords.clone()
                        },
                        latest_published_at: merged
                            .sites
                            .get(&dom)
                            .map(|p| p.latest_published_at.clone())
                            .unwrap_or_default(),
                        summary: site.summary,
                        source: "agent".into(),
                        updated_at: now_unix(),
                    };
                    topics::apply_agent_site(&mut updated_topics, profile);
                    sites_enriched += 1;
                }
                Err(e) => {
                    if report.errors.len() < 10 {
                        eprintln!("sorter site enrichment skipped ({dom}): {e}");
                    }
                    break;
                }
            }
        }
        if sites_enriched > 0 {
            let _ = updated_topics.save(&topics::topics_path(&state.data_dir));
        }
        {
            let mut t = state.topics.write().await;
            *t = updated_topics;
        }
    } else {
        let _ = merged.save(&topics::topics_path(&state.data_dir));
        {
            let mut t = state.topics.write().await;
            *t = merged;
        }
    }
    let topics_sites = state.topics.read().await.sites.len();
    let mut errors = report.errors.clone();
    if let Some(e) = save_err {
        errors.push(format!("lexicon save failed: {e}"));
    }
    if let Some(e) = &report.agent_error {
        // Keep the live status informative without failing the cycle.
        if errors.len() < 12 {
            errors.push(format!("agent: {e}"));
        }
    }
    if let Ok(mut st) = state.sorter_status.lock() {
        st.running = false;
        st.cycles += 1;
        st.words_requested_total += report.requested;
        st.agent_entries_total += report.agent_entries;
        st.translated_total += report.translated;
        st.added_total += report.added;
        st.sites_enriched_total += sites_enriched;
        st.last_words = report.requested;
        st.last_agent_entries = report.agent_entries;
        st.last_translated = report.translated;
        st.last_added = report.added;
        st.last_sites_enriched = sites_enriched;
        st.last_cycle_unix = now_unix();
        st.last_error = if errors.is_empty() {
            None
        } else {
            Some(errors.join(" | "))
        };
        st.lexicon_entries = lexicon.len();
        st.topics_sites = topics_sites;
    }
    let report_out = SorterTickReport {
        requested_words: report.requested,
        agent_entries: report.agent_entries,
        translated: report.translated,
        added: report.added,
        sites_enriched,
        lexicon_entries: lexicon.len(),
        topics_sites,
        words: report
            .words
            .iter()
            .map(|w| serde_json::to_value(w).unwrap_or_default())
            .collect(),
        errors,
    };
    state.agents.mark_finish(
        "sorter",
        tick_started.elapsed().as_millis() as u64,
        format!(
            "words {} (+{} agent, {} translated, +{} added) | sites enriched {} | lexicon {}",
            report_out.requested_words,
            report_out.agent_entries,
            report_out.translated,
            report_out.added,
            report_out.sites_enriched,
            report_out.lexicon_entries
        ),
        if report_out.errors.is_empty() {
            None
        } else {
            Some(report_out.errors.join(" | "))
        },
    );
    report_out
}

/// Start the background sorter AI agent + auto-lexicon loop. Runs only when
/// the agent is enabled or automatic translation growth is on.
pub fn start_sorter_agent(state: Arc<AppState>) {
    let cfg = state.sorter.config.clone();
    let interval = cfg.interval_secs.max(5);
    let batch = cfg.batch_size.max(1);
    tokio::spawn(async move {
        // Polled loop: admin optional flags can enable/disable the sorter live.
        let mut last: Option<tokio::time::Instant> = None;
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if !state.effective_sorter_agent() {
                continue;
            }
            let due = last
                .map(|t| t.elapsed() >= Duration::from_secs(interval))
                .unwrap_or(true);
            if !due {
                continue;
            }
            last = Some(tokio::time::Instant::now());
            let report = sorter_tick(&state, batch, None, 2).await;
            if report.added > 0 || report.sites_enriched > 0 {
                eprintln!(
                    "sorter-agent: words {} (+{} agent, {} translated, +{} added) | sites enriched {} | lexicon {} | topics {} | errors {}",
                    report.requested_words,
                    report.agent_entries,
                    report.translated,
                    report.added,
                    report.sites_enriched,
                    report.lexicon_entries,
                    report.topics_sites,
                    report.errors.len()
                );
            }
        }
    });
}

/// One finder-helper discovery + benchmark + suggestion cycle. Persists
/// models, benchmark rows and sorter/index-management suggestions in SQLite.
pub async fn finder_helper_tick(state: &Arc<AppState>) -> FinderHelperTickReport {
    let tick_started = std::time::Instant::now();
    state.agents.mark_start("finder-helper");
    let enabled = state.effective_finder_helper_agent();
    if let Ok(mut st) = state.finder_helper_status.lock() {
        st.enabled = enabled;
        st.running = enabled;
    }
    let now = now_unix() as i64;
    let mut finder_cfg = state.finder_helper.config.clone();
    finder_cfg.enabled = enabled;
    let finder = FinderHelper::new(finder_cfg);
    let report = finder.run_cycle(&state.store, now).await;
    let models_stored = state
        .store
        .lock()
        .map(|s| s.finder_models(1000).len())
        .unwrap_or(0);
    if let Ok(mut st) = state.finder_helper_status.lock() {
        st.running = false;
        st.enabled = enabled;
        st.cycles += 1;
        st.models_discovered_total += report.models_discovered;
        st.benchmarks_total += report.benchmarks_run;
        st.benchmarks_ok_total += report.benchmarks_ok;
        st.models_stored = models_stored;
        st.last_models_discovered = report.models_discovered;
        st.last_benchmarks_run = report.benchmarks_run;
        st.last_benchmarks_ok = report.benchmarks_ok;
        if report.best_model.is_some() {
            st.best_model = report.best_model.clone();
            st.best_score = report.best_score;
        }
        st.suggested_model = report.suggested_model.clone();
        st.last_run_unix = now_unix();
        st.last_error = if report.errors.is_empty() {
            None
        } else {
            Some(report.errors.join(" | "))
        };
    }
    state.agents.mark_finish(
        "finder-helper",
        tick_started.elapsed().as_millis() as u64,
        format!(
            "models discovered {} (stored {}) | benchmarks {}/{} ok | suggested {:?}",
            report.models_discovered,
            report.models_stored,
            report.benchmarks_ok,
            report.benchmarks_run,
            report.suggested_model
        ),
        if report.errors.is_empty() {
            None
        } else {
            Some(report.errors.join(" | "))
        },
    );
    report
}

/// Start the legacy finder-helper background loop. Off unless explicitly
/// enabled with `--finder-helper-agent` / `FINDER_HELPER_AGENT_ENABLED=true`.
pub fn start_finder_helper(state: Arc<AppState>) {
    let interval = state.finder_helper.config.interval_secs.max(10);
    tokio::spawn(async move {
        // Polled loop: admin optional flags can enable/disable the helper live.
        let mut last: Option<tokio::time::Instant> = None;
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if !state.effective_finder_helper_agent() {
                continue;
            }
            let due = last
                .map(|t| t.elapsed() >= Duration::from_secs(interval))
                .unwrap_or(true);
            if !due {
                continue;
            }
            last = Some(tokio::time::Instant::now());
            let report = finder_helper_tick(&state).await;
            eprintln!(
                "finder-helper: models discovered {} (stored {}) | benchmarks {}/{} ok | best {:?} | suggested {:?} | errors {}",
                report.models_discovered,
                report.models_stored,
                report.benchmarks_ok,
                report.benchmarks_run,
                report.best_model,
                report.suggested_model,
                report.errors.len()
            );
        }
    });
}

/// One result-quality/sorting background-agent cycle. Scans recent weak
/// queries (few local hits), runs the same strict Google-level quality gate +
/// keyless external search + crawl/index rescue used by live searches (with
/// optional deterministic fallback) and logs improvements. `force` runs the
/// deterministic algorithm even when the agent flag is off (manual admin/CLI).
#[derive(Debug, Clone, Serialize, Default)]
pub struct ResultAgentTickReport {
    pub enabled: bool,
    pub ran: bool,
    pub queries_checked: usize,
    pub improved_queries: Vec<String>,
    pub external_results: usize,
    pub attempted: usize,
    pub indexed: usize,
    pub queued: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
    pub message: String,
}

pub async fn result_agent_tick(state: &Arc<AppState>, force: bool) -> ResultAgentTickReport {
    let enabled = state.effective_result_agent();
    let t0 = std::time::Instant::now();
    state.agents.mark_start("result-sort");
    let mut report = ResultAgentTickReport {
        enabled,
        ..Default::default()
    };
    if !enabled && !force {
        report.message =
            "result-sort agent disabled (enable with --result-agent); deterministic fallback available via manual run"
                .into();
        state.agents.mark_finish(
            "result-sort",
            t0.elapsed().as_millis() as u64,
            report.message.clone(),
            None,
        );
        return report;
    }
    report.ran = true;
    let cfg = state.result_agent_config.clone();
    let max_queries = cfg.max_queries.max(1);
    let candidates = state
        .store
        .lock()
        .map(|st| st.weak_queries(max_queries * 3, cfg.weak_hits))
        .unwrap_or_default();
    let mut processed = 0usize;
    for q in candidates {
        if processed >= max_queries {
            break;
        }
        if search_rescue::has_site_operator(&q) || rescue_cooling(state, &q) {
            report.skipped += 1;
            continue;
        }
        let Some(ext_q) = search_rescue::external_query(&q, None) else {
            report.skipped += 1;
            continue;
        };
        processed += 1;
        report.queries_checked += 1;
        let out = perform_web_rescue(state, &ext_q, state.default_safe_search()).await;
        report.external_results += out.external_results;
        report.attempted += out.attempted;
        report.indexed += out.indexed;
        report.queued += out.queued;
        if let Some(err) = out.error.clone() {
            if report.errors.len() < 8 {
                report.errors.push(format!("{q}: {err}"));
            }
        }
        if out.indexed > 0 {
            report.improved_queries.push(q.clone());
            clear_rescue_cooldown(state, &q);
            if let Ok(st) = state.store.lock() {
                st.audit_log(
                    "result-agent",
                    "improve",
                    &format!(
                        "query={q:?} external={} attempted={} indexed={} queued={}",
                        out.external_results, out.attempted, out.indexed, out.queued
                    ),
                );
            }
        } else {
            report.skipped += 1;
            mark_rescue_cooldown(state, &q);
        }
    }
    report.message = if report.improved_queries.is_empty() {
        format!(
            "checked {} weak queries; no new pages indexed ({} skipped)",
            report.queries_checked, report.skipped
        )
    } else {
        format!(
            "improved {} weak queries; indexed {} pages (external {} results, {} queued, {} skipped)",
            report.improved_queries.len(),
            report.indexed,
            report.external_results,
            report.queued,
            report.skipped
        )
    };
    state.agents.mark_finish(
        "result-sort",
        t0.elapsed().as_millis() as u64,
        report.message.clone(),
        if report.errors.is_empty() {
            None
        } else {
            Some(report.errors.join(" | "))
        },
    );
    report
}

/// Start the result-quality/sorting background loop. Off by default; enable
/// with `--result-agent` / `RESULT_AGENT_ENABLED=true`. The loop runs
/// deterministically without any LLM when the search/sorter models are off.
pub fn start_result_agent(state: Arc<AppState>) {
    let interval = state.result_agent_config.interval_secs.max(30);
    tokio::spawn(async move {
        // Poll the persisted admin control so the optional flags can be
        // toggled live (default off) without restarting the server.
        let mut last: Option<tokio::time::Instant> = None;
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if !state.effective_result_agent() {
                continue;
            }
            let due = last
                .map(|t| t.elapsed() >= Duration::from_secs(interval))
                .unwrap_or(true);
            if !due {
                continue;
            }
            last = Some(tokio::time::Instant::now());
            let report = result_agent_tick(&state, false).await;
            if report.ran {
                eprintln!(
                    "result-sort: checked {} weak queries | improved {:?} | external {} | indexed {} | queued {} | errors {}",
                    report.queries_checked,
                    report.improved_queries,
                    report.external_results,
                    report.indexed,
                    report.queued,
                    report.errors.len()
                );
            }
        }
    });
}

/// Unified starter for every non-chat background agent (crawler wave,
/// discovery, sorter/lexicon, finder-helper, result-sort). The chat/summary
/// AI agent is the only AI feature outside this set. Every worker shares the
/// same registry/spec shape and has a deterministic fallback when LLM
/// features are disabled.
pub fn start_background_agents(state: Arc<AppState>, interval_secs: u64, batch: usize) {
    start_auto_crawler(state.clone(), interval_secs, batch);
    start_sorter_agent(state.clone());
    start_finder_helper(state.clone());
    start_result_agent(state);
}

const PER_PAGE: usize = 10;

/// Parse a loose boolean query/JSON flag (`1/true/yes/on`, `0/false/no/off`).
pub fn parse_bool_flag(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Parse an optional Safe Search request param; `None` means no explicit
/// user choice (server defaults to ON unless admin-forced).
pub fn parse_safe_search_param(v: Option<&String>) -> Option<bool> {
    v.map(|s| parse_bool_flag(s))
}

#[derive(Deserialize)]
pub struct SearchParams {
    q: Option<String>,
    page: Option<usize>,
    limit: Option<usize>,
    /// `relevance` (default) or `newest`.
    sort: Option<String>,
    /// Optional vertical: `sites` renders the domain/site grid.
    tab: Option<String>,
    /// Search section: `all` (default), `news` (news articles only, newest
    /// first), `sites` or `ai` (AI handled client-side).
    section: Option<String>,
    /// When truthy (`1`/`true`), run AI sorting over the top 50 results
    /// after the normal search algorithm and reorder them by relevance.
    ai_sort: Option<String>,
    /// User Safe Search preference (`1`/`true`/`on` or `0`/`false`/`off`).
    /// Ignored (forced ON) when the admin locks Safe Search; defaults to ON.
    safe_search: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct SitelinkOut {
    title: String,
    url: String,
    description: String,
}

#[derive(Serialize)]
pub struct SearchHitOut {
    title: String,
    url: String,
    domain: String,
    lang: String,
    published_at: String,
    snippet_html: String,
    score: f64,
    /// Dominant site/document topic from the growing lexicon.
    #[serde(skip_serializing_if = "String::is_empty")]
    topic: String,
    /// 1-based rank on this page.
    rank: usize,
    /// Google-style subpage links. At most ONE result per page carries these.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sitelinks: Vec<SitelinkOut>,
}

#[derive(Serialize, Clone, Default)]
pub struct FacetCount {
    pub value: String,
    pub count: usize,
}

#[derive(Serialize, Clone, Default)]
pub struct SearchFacets {
    pub topics: Vec<FacetCount>,
    pub languages: Vec<FacetCount>,
    pub domains: Vec<FacetCount>,
    pub years: Vec<FacetCount>,
}

#[derive(Serialize)]
pub struct SearchOut {
    query: String,
    count: usize,
    page: usize,
    total_pages: usize,
    took_ms: u64,
    sort: String,
    section: String,
    /// Query intelligence metadata (intent/topic/language/transliteration).
    intent: String,
    intent_label: String,
    lang: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    topic: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    transliteration: String,
    has_operator: bool,
    is_question: bool,
    facets: SearchFacets,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    suggestions: Vec<String>,
    /// "Did you mean" correction when a query word is unknown and a close
    /// in-vocabulary correction returns results.
    #[serde(skip_serializing_if = "Option::is_none")]
    did_you_mean: Option<String>,
    /// Themes from the top results (query words excluded), for "related
    /// searches" chips. Empty on pages with no hits.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    related_searches: Vec<String>,
    /// Whether the top results were reordered by AI sorting.
    ai_sorted: bool,
    /// True when the ordering came from the configured LLM (false = lexical fallback).
    ai_sort_used_llm: bool,
    /// Time spent in the AI sorting step.
    ai_sort_took_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    ai_sort_error: Option<String>,
    /// Metadata from the relevance-triggered keyless external web-search
    /// rescue (when AI sorting judged local first-page results irrelevant).
    #[serde(skip_serializing_if = "Option::is_none")]
    web_rescue: Option<search_rescue::WebRescueOut>,
    /// Effective Safe Search state applied to this response.
    safe_search: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    results: Vec<SearchHitOut>,
}

struct LocalSearchPass {
    hits: Vec<(usize, f64)>,
    terms: Vec<String>,
    auto_corrected_query: Option<String>,
}

/// Run the local search algorithm (typo recovery, news filter, newest sort)
/// against a given index snapshot. Called once initially and again after a
/// web-search rescue refreshes the index.
fn local_search_pass(
    idx: &Index,
    q: &str,
    fetch: usize,
    sort: &str,
    section: &str,
    safe_search: bool,
) -> LocalSearchPass {
    let mut terms = scoring_terms(&parse_query(q));
    let mut hits = idx.search_safe(q, fetch, safe_search);
    // Zero-result typo recovery: when the raw query returns nothing and a
    // bounded edit-distance correction exists in the vocabulary, run the
    // corrected query automatically instead of showing an empty page. Works
    // fully offline / with every AI feature disabled.
    let mut auto_corrected_query: Option<String> = None;
    if hits.is_empty() && !q.contains(':') && !q.contains('"') && !q.contains('-') {
        if let Some(fixed) = idx.correct_query(q) {
            let alt = idx.search_safe(&fixed, fetch, safe_search);
            if !alt.is_empty() {
                hits = alt;
                terms = scoring_terms(&parse_query(&fixed));
                auto_corrected_query = Some(fixed);
            }
        }
    }
    if section == "news" {
        hits.retain(|(pos, _)| is_news_doc(&idx.docs()[*pos]));
    }
    if safe_search {
        hits.retain(|(pos, _)| !idx.docs()[*pos].unsafe_flag);
    }
    if sort == "newest" || section == "news" {
        hits.sort_by(|a, b| {
            let da = idx.docs()[a.0].published_at.trim();
            let db = idx.docs()[b.0].published_at.trim();
            let ha = da.chars().count() >= 8;
            let hb = db.chars().count() >= 8;
            // Dated articles first, newest date first, then relevance score.
            hb.cmp(&ha)
                .then_with(|| if ha && hb { db.cmp(da) } else { std::cmp::Ordering::Equal })
                .then_with(|| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal))
        });
    }
    LocalSearchPass {
        hits,
        terms,
        auto_corrected_query,
    }
}

/// Build the top-`n` candidate list handed to the AI sorting agent.
fn build_sort_candidates(
    idx: &Index,
    hits: &[(usize, f64)],
    n: usize,
) -> Vec<ai_sort::SortCandidate> {
    let take = n.min(hits.len());
    hits[..take]
        .iter()
        .enumerate()
        .map(|(i, (pos, _))| {
            let doc = &idx.docs()[*pos];
            let snippet_src = if !doc.meta_desc.trim().is_empty() {
                format!("{} {}", doc.meta_desc, doc.body)
            } else {
                doc.body.clone()
            };
            ai_sort::SortCandidate {
                index: i + 1,
                title: ai_sort::clean_snippet(&doc.title, 140),
                url: doc.url.clone(),
                domain: doc.domain.clone(),
                snippet: ai_sort::clean_snippet(&snippet_src, 320),
            }
        })
        .collect()
}

/// Stable AI-sort cache key: model + lowercased query + FNV-1a hash of the
/// candidate URLs. Shared by `run_search` and the live-feedback improvement
/// pass so an agent ordering produced on dislike is reused by the reloaded
/// search request.
fn sort_cache_key(
    model: &str,
    q: &str,
    candidates: &[ai_sort::SortCandidate],
    safe_search: bool,
) -> String {
    let mut hash: u64 = 0xcbf29ce484222325u64 ^ (q.trim().to_lowercase().len() as u64);
    for ch in q.trim().to_lowercase().bytes() {
        hash ^= ch as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    for c in candidates {
        for ch in c.url.bytes() {
            hash ^= ch as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash ^= 0x1f;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!(
        "sort:v4:{}:{}:{:016x}",
        if safe_search { "safe" } else { "open" },
        model,
        hash
    )
}

/// Synchronous relevance-rescue tool: search keyless external engines via
/// `web_discovery` (ddgs, no API keys/Google), crawl selected unindexed
/// results concurrently, append them incrementally to the live index, persist
/// `docs.json` + SQLite, and let the caller re-run the local search + AI sort.
/// Failed/empty pages are queued in the crawl frontier as `web-discovery`.
async fn perform_web_rescue(
    state: &AppState,
    query: &str,
    safe_search: bool,
) -> search_rescue::WebRescueOut {
    let t0 = std::time::Instant::now();
    let mut out = search_rescue::WebRescueOut {
        used: true,
        query: query.to_string(),
        ..Default::default()
    };
    let control = state
        .store
        .lock()
        .map(|st| CrawlControl::load(&st))
        .unwrap_or_default();
    let mut cfg = web_discovery::DiscoveryConfig::from_env();
    let max_pages = state
        .ai
        .config
        .rescue_max_pages
        .clamp(1, web_discovery::MAX_RESULTS_PER_QUERY);
    // External search must always supply a Google-like number of results
    // (at least 20–30) to the crawler, regardless of a low DISCOVERY_RESULTS.
    let min_external = max_pages
        .max(20)
        .min(web_discovery::MAX_RESULTS_PER_QUERY);
    if cfg.results_per_query < min_external {
        cfg.results_per_query = min_external;
    }
    let found = match web_discovery::search_web(
        &cfg,
        query,
        &control.allow_domains,
        &control.block_domains,
        safe_search || control.safe_search_forced,
    )
    .await
    {
        Ok(items) => items,
        Err(err) => {
            out.error = Some(err);
            out.took_ms = t0.elapsed().as_millis() as u64;
            return out;
        }
    };
    out.external_results = found.len();
    if found.is_empty() {
        out.skipped = Some("no external results".into());
        out.took_ms = t0.elapsed().as_millis() as u64;
        return out;
    }
    let indexed: HashSet<String> = {
        let idx = state.index.read().await;
        idx.docs()
            .iter()
            .map(|d| {
                crawler::canonicalize_url(&d.url)
                    .unwrap_or_else(|| d.url.clone())
                    .trim_end_matches('/')
                    .to_lowercase()
            })
            .collect()
    };
    let picks = search_rescue::pick_unindexed(&found, &indexed, max_pages);
    if picks.is_empty() {
        out.skipped = Some("external results already indexed".into());
        out.took_ms = t0.elapsed().as_millis() as u64;
        return out;
    }
    out.attempted = picks.len();
    // Supply the crawler database with every selected external result (up to
    // 20–30 URLs) as high-priority `web-discovery` frontier rows before
    // crawling them immediately. Successful pages are marked crawled below;
    // failed ones remain pending for the background crawler.
    if let Ok(store) = state.store.lock() {
        let mut queued = 0usize;
        for item in &picks {
            match store.queue_admin_add(
                &item.url,
                &item.domain,
                0,
                DISCOVERY_RESULT_PRIORITY,
                "web-discovery",
                true,
            ) {
                Ok(_) => queued += 1,
                Err(e) => eprintln!("search-rescue: queue failed {}: {e}", item.url),
            }
        }
        out.queued = queued;
    }
    let base_id = {
        let idx = state.index.read().await;
        idx.docs().iter().map(|d| d.id + 1).max().unwrap_or(0)
    };
    let client = crawler::http_client();
    let timeout_secs = state.ai.config.rescue_timeout_secs.clamp(3, 45);
    let futs = picks.iter().enumerate().map(|(i, item)| {
        let client = client.clone();
        let url = item.url.clone();
        let id = base_id + i;
        async move {
            match tokio::time::timeout(
                Duration::from_secs(timeout_secs),
                crawler::crawl_url(&client, &url, id),
            )
            .await
            {
                Ok(Ok(doc)) => Ok(doc),
                Ok(Err(e)) => Err(format!(
                    "{url}: {}",
                    e.chars().take(160).collect::<String>()
                )),
                Err(_) => Err(format!("{url}: timeout after {timeout_secs}s")),
            }
        }
    });
    let results = futures_util::future::join_all(futs).await;
    let mut fetched: Vec<Doc> = Vec::new();
    let mut fetched_urls: Vec<String> = Vec::new();
    let mut failed: Vec<(String, String)> = Vec::new();
    let mut first_error: Option<String> = None;
    for (item, res) in picks.iter().zip(results.into_iter()) {
        match res {
            Ok(doc) => {
                if doc.title.trim().is_empty() && doc.body.trim().is_empty() {
                    failed.push((item.url.clone(), item.domain.clone()));
                } else {
                    fetched_urls.push(item.url.clone());
                    fetched.push(doc);
                }
            }
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(err);
                }
                failed.push((item.url.clone(), item.domain.clone()));
            }
        }
    }
    if !fetched_urls.is_empty() {
        if let Ok(store) = state.store.lock() {
            for url in &fetched_urls {
                let _ = store.queue_finish(url, true);
            }
        }
    }
    if !failed.is_empty() {
        if let Ok(store) = state.store.lock() {
            for (url, domain) in &failed {
                // They were added to the frontier before crawling; ensure the
                // rows exist and stay pending for the background crawler.
                let _ = store.queue_admin_add(
                    url,
                    domain,
                    0,
                    DISCOVERY_RESULT_PRIORITY,
                    "web-discovery",
                    true,
                );
            }
        }
    }
    out.error = if fetched.is_empty() { first_error } else { None };
    if fetched.is_empty() {
        out.took_ms = t0.elapsed().as_millis() as u64;
        return out;
    }
    // Add to the live index + persist under the shared persistence lock so a
    // concurrent auto-crawl tick merges instead of overwriting these docs.
    let persist = state.persist_lock.lock().await;
    let added_docs = {
        let mut idx = write_index(state).await;
        let before = idx.len();
        idx.add_docs(fetched);
        idx.docs()[before..].to_vec()
    };
    // Stream the full corpus to docs.json without cloning it; persist_lock
    // guarantees no swap can happen between the append and the write.
    let write_res = {
        let idx = state.index.read().await;
        block_cpu(|| write_docs_json(&state.data_dir, idx.docs()))
    };
    if let Err(e) = write_res {
        out.error = Some(match out.error {
            Some(prev) => format!("{prev}; save failed: {e}"),
            None => format!("save failed: {e}"),
        });
    }
    if let Ok(mut store) = state.store.lock() {
        if let Err(e) = store.upsert_docs(&added_docs) {
            eprintln!("search-rescue: sqlite upsert failed: {e}");
        }
        store.audit_log(
            "search-rescue",
            "web-discovery",
            &format!(
                "query={:?} external={} attempted={} indexed={} queued={}",
                query,
                out.external_results,
                out.attempted,
                added_docs.len(),
                out.queued
            ),
        );
    }
    if let Ok(mut seen) = state.last_seen.lock() {
        *seen = file_stamp(&state.data_dir);
    }
    drop(persist);
    if let Ok(mut guard) = state.home_cache.lock() {
        *guard = None;
    }
    trim_allocator();
    out.sources = added_docs.iter().map(|d| d.url.clone()).collect();
    out.indexed = added_docs.len();
    if out.indexed == 0 && out.error.is_none() {
        out.skipped = Some("crawled pages were already indexed".into());
    }
    out.took_ms = t0.elapsed().as_millis() as u64;
    out
}

/// Per-query rescue cooldown: after a rescue yields no new local hits or a
/// still-irrelevant verdict, avoid hammering external engines/crawlers on
/// every retry of the same query for a few minutes.
const RESCUE_COOLDOWN_SECS: i64 = 300;

fn rescue_cooldown_key(q: &str) -> String {
    format!("rescue-cd:v2:{}", q.trim().to_lowercase())
}

fn rescue_cooling(state: &AppState, q: &str) -> bool {
    let key = rescue_cooldown_key(q);
    let now = now_unix() as i64;
    state
        .store
        .lock()
        .ok()
        .and_then(|store| store.get_ai_cache(&key))
        .and_then(|(answer, _)| answer.trim().parse::<i64>().ok())
        .map(|ts| now.saturating_sub(ts) < RESCUE_COOLDOWN_SECS)
        .unwrap_or(false)
}

fn mark_rescue_cooldown(state: &AppState, q: &str) {
    let key = rescue_cooldown_key(q);
    if let Ok(store) = state.store.lock() {
        store.put_ai_cache(&key, &(now_unix() as i64).to_string(), "[]");
    }
}

/// Clear the per-query rescue cooldown so the AI sorter may run external
/// rescue again after a user explicitly asked to improve a disliked page.
fn clear_rescue_cooldown(state: &AppState, q: &str) {
    let key = rescue_cooldown_key(q);
    if let Ok(store) = state.store.lock() {
        store.delete_ai_cache(&key);
    }
}

/// Priority assigned to top external search results queued in `crawl_queue`
/// after a dislike in the live-feedback widget. Higher than regular seeds
/// (1000–1200) and discovery results (1800), so failures retry early.
const LIVE_FEEDBACK_PRIORITY: f64 = 2300.0;
/// How many top keyless external results are added to the crawler database
/// and considered for immediate indexing on a dislike.
const LIVE_FEEDBACK_EXTERNAL_RESULTS: usize = 30;

#[derive(Default)]
struct AgentImproveOut {
    improved: bool,
    used_llm: bool,
    page_relevant: Option<bool>,
    error: Option<String>,
}

/// Ask the result-sorting agent to review and improve the refreshed candidate
/// window after live-feedback indexing. Clears any rescue cooldown, runs a
/// fresh assessment (LLM when enabled, deterministic heuristic fallback
/// otherwise) and writes LLM assessments into the `sort:v4` cache keyed by
/// model + query + URL hash so the reloaded search request applies the
/// improved order immediately.
async fn improve_search_with_agent(
    state: &Arc<AppState>,
    query: &str,
    section: &str,
    page: usize,
    safe_search: bool,
) -> AgentImproveOut {
    let mut out = AgentImproveOut::default();
    clear_rescue_cooldown(state, query);
    let llm_available = state.effective_search_agent() && state.effective_ai_sort();
    let section_norm = if section == "news" { "news" } else { "all" };
    // Mirror `run_search`'s window/order exactly (SPA page limit 10,
    // news sorted newest-first) so the precomputed ordering hits the same
    // `sort:v4` cache key when the reloaded results page requests `ai_sort=1`.
    let fetch = if section_norm == "news" {
        500
    } else {
        ((page + 1) * 10).max(100).min(500)
    };
    let sort_mode = if section_norm == "news" { "newest" } else { "relevance" };
    let candidates = {
        let idx = state.index.read().await;
        let pass = local_search_pass(&idx, query, fetch, sort_mode, section_norm, safe_search);
        let n = pass.hits.len().min(ai_sort::AI_SORT_MAX_CANDIDATES);
        build_sort_candidates(&idx, &pass.hits, n)
    };
    if candidates.is_empty() {
        out.error = Some("no local candidates to improve".into());
        return out;
    }
    let cache_key = sort_cache_key(&state.ai.config.model, query, &candidates, safe_search);
    let timeout = state.ai.config.sort_timeout_secs;
    let (mut assessment, used_llm, err) = if llm_available {
        ai_sort::assess_candidates_safe(&state.ai.config, query, &candidates, timeout, safe_search)
            .await
    } else {
        (
            ai_sort::heuristic_assessment_safe(query, &candidates, safe_search),
            false,
            None,
        )
    };
    if assessment.page_relevant.is_none() {
        assessment.page_relevant = Some(ai_sort::heuristic_relevance(query, &candidates));
    }
    let valid = ai_sort::validate_order(&assessment.order, candidates.len());
    if used_llm && valid {
        if let Ok(store) = state.store.lock() {
            if let Ok(serialized) = serde_json::to_string(&assessment) {
                store.put_ai_cache(&cache_key, &serialized, "[]");
            }
        }
    }
    out.improved = valid;
    if !valid {
        out.error = Some("agent returned an invalid ordering".into());
    }
    out.used_llm = used_llm;
    out.page_relevant = assessment.page_relevant;
    out.error = err.or(out.error);
    out
}

/// Append fetched feedback pages incrementally to the live index and persist
/// docs.json + SQLite under the shared persistence lock (never overwriting
/// concurrent auto-crawl additions; the crawler's merge phase also preserves
/// these pages if its rebuild started earlier).
async fn append_docs_live(
    state: &Arc<AppState>,
    fetched: Vec<Doc>,
) -> (Vec<Doc>, Option<String>) {
    let persist = state.persist_lock.lock().await;
    let added_docs = {
        let mut idx = write_index(state).await;
        let before = idx.len();
        idx.add_docs(fetched);
        idx.docs()[before..].to_vec()
    };
    let write_res = {
        let idx = state.index.read().await;
        block_cpu(|| write_docs_json(&state.data_dir, idx.docs()))
    };
    if let Ok(mut store) = state.store.lock() {
        if let Err(e) = store.upsert_docs(&added_docs) {
            eprintln!("live-feedback: sqlite upsert failed: {e}");
        }
    }
    if let Ok(mut seen) = state.last_seen.lock() {
        *seen = file_stamp(&state.data_dir);
    }
    drop(persist);
    if let Ok(mut guard) = state.home_cache.lock() {
        *guard = None;
    }
    trim_allocator();
    (added_docs, write_res.err())
}

/// Run the live-feedback side effect for a dislike: keyless external search
/// for the top 20 results, add them to the crawler database queue, crawl and
/// index unindexed pages immediately, ask the AI sorter to improve the
/// refreshed ordering, and log everything to the user CSV log.
async fn run_live_feedback(
    state: &Arc<AppState>,
    user_key: &str,
    query: &str,
    vote: &str,
    results: Vec<live_feedback::FeedbackResultItem>,
    page: usize,
    section: &str,
    safe_search: bool,
) -> live_feedback::LiveFeedbackOut {
    let t0 = std::time::Instant::now();
    let section_norm = if section == "news" { "news" } else { "all" };
    let csv_path = state.data_dir.join(live_feedback::FEEDBACK_FILE);
    let mut out = live_feedback::LiveFeedbackOut {
        ok: true,
        vote: vote.to_string(),
        csv: csv_path.to_string_lossy().to_string(),
        ..Default::default()
    };
    let mut record = live_feedback::FeedbackRecord {
        timestamp: now_unix() as i64,
        user_key: user_key.to_string(),
        query: query.to_string(),
        vote: vote.to_string(),
        page,
        section: section_norm.to_string(),
        result_count: results.len(),
        results,
        ..Default::default()
    };
    let mut errors: Vec<String> = Vec::new();
    if vote == "dislike" {
        out.refresh = true;
        let (allow, block) = state
            .store
            .lock()
            .map(|st| {
                let c = CrawlControl::load(&st);
                (c.allow_domains, c.block_domains)
            })
            .unwrap_or_default();
        if let Some(ext_q) = live_feedback::external_search_query(query) {
            out.external_query = Some(ext_q.clone());
            record.external_query = ext_q.clone();
            let mut cfg = web_discovery::DiscoveryConfig::from_env();
            cfg.results_per_query = LIVE_FEEDBACK_EXTERNAL_RESULTS;
            cfg.timeout_secs = cfg.timeout_secs.max(30);
            match web_discovery::search_web(&cfg, &ext_q, &allow, &block, safe_search).await {
                Ok(found) => {
                    out.external_results = found.len();
                    record.external_results = found.len();
                    let top: Vec<_> = found
                        .into_iter()
                        .take(LIVE_FEEDBACK_EXTERNAL_RESULTS)
                        .collect();
                    let indexed: HashSet<String> = {
                        let idx = state.index.read().await;
                        idx.docs()
                            .iter()
                            .map(|d| live_feedback::url_key(&d.url))
                            .collect()
                    };
                    let picks = search_rescue::pick_unindexed(&top, &indexed, top.len());
                    // Always add the top external results to the crawler
                    // database queue (`crawl_queue`) as the live-feedback
                    // source with high priority.
                    let mut crawler_added = 0usize;
                    if let Ok(store) = state.store.lock() {
                        for item in &top {
                            match store.queue_admin_add(
                                &item.url,
                                &item.domain,
                                0,
                                LIVE_FEEDBACK_PRIORITY,
                                "live-feedback",
                                false,
                            ) {
                                Ok(true) => crawler_added += 1,
                                Ok(false) => {
                                    let _ = store.queue_set_priority(
                                        &item.url,
                                        LIVE_FEEDBACK_PRIORITY,
                                    );
                                    crawler_added += 1;
                                }
                                Err(e) => errors.push(format!("queue {}: {e}", item.url)),
                            }
                        }
                    }
                    out.crawler_added = crawler_added;
                    record.crawler_added = crawler_added;
                    out.attempted = picks.len();
                    record.attempted = picks.len();
                    let mut fetched: Vec<(String, Doc)> = Vec::new();
                    let mut failed: Vec<(String, String, String)> = Vec::new();
                    if !picks.is_empty() {
                        let base_id = {
                            let idx = state.index.read().await;
                            idx.docs().iter().map(|d| d.id + 1).max().unwrap_or(0)
                        };
                        let client = crawler::http_client();
                        let timeout_secs = state.ai.config.rescue_timeout_secs.clamp(3, 45);
                        let futs = picks.iter().enumerate().map(|(i, item)| {
                            let client = client.clone();
                            let url = item.url.clone();
                            let id = base_id + i;
                            async move {
                                match tokio::time::timeout(
                                    Duration::from_secs(timeout_secs),
                                    crawler::crawl_url(&client, &url, id),
                                )
                                .await
                                {
                                    Ok(Ok(doc)) => Ok(doc),
                                    Ok(Err(e)) => Err(format!(
                                        "{url}: {}",
                                        e.chars().take(160).collect::<String>()
                                    )),
                                    Err(_) => Err(format!("{url}: timeout after {timeout_secs}s")),
                                }
                            }
                        });
                        let crawled = futures_util::future::join_all(futs).await;
                        for (item, res) in picks.iter().zip(crawled.into_iter()) {
                            match res {
                                Ok(doc)
                                    if doc.title.trim().is_empty() && doc.body.trim().is_empty() =>
                                {
                                    let err = format!("{}: empty page", item.url);
                                    errors.push(err.clone());
                                    failed.push((item.url.clone(), item.domain.clone(), err));
                                }
                                Ok(doc) => fetched.push((item.url.clone(), doc)),
                                Err(err) => {
                                    errors.push(err.clone());
                                    failed.push((item.url.clone(), item.domain.clone(), err));
                                }
                            }
                        }
                    }
                    // Update crawler queue state: fetched pages are indexed
                    // now so mark their rows crawled; already-indexed top
                    // results must not be re-crawled; failed picks stay
                    // pending in the queue for the background crawler.
                    if let Ok(store) = state.store.lock() {
                        for (url, _) in &fetched {
                            let _ = store.queue_finish(url, true);
                        }
                        for item in &top {
                            let k = live_feedback::url_key(&item.url);
                            if indexed.contains(&k) {
                                let _ = store.queue_finish(&item.url, true);
                            }
                        }
                        for (url, domain, _) in &failed {
                            let _ = store.queue_admin_add(
                                url,
                                domain,
                                0,
                                LIVE_FEEDBACK_PRIORITY,
                                "live-feedback",
                                true,
                            );
                        }
                    }
                    if !fetched.is_empty() {
                        let docs: Vec<Doc> =
                            fetched.into_iter().map(|(_, doc)| doc).collect();
                        let (added_docs, save_err) =
                            append_docs_live(state, docs).await;
                        out.sources = added_docs.iter().map(|d| d.url.clone()).collect();
                        out.indexed = added_docs.len();
                        record.indexed = out.indexed;
                        if let Some(e) = save_err {
                            errors.push(format!("save failed: {e}"));
                        }
                    }
                }
                Err(err) => errors.push(err),
            }
        }
        let agent =
            improve_search_with_agent(state, query, section_norm, page, safe_search).await;
        out.improved = agent.improved;
        out.agent_used_llm = agent.used_llm;
        out.agent_page_relevant = agent.page_relevant;
        out.agent_error = agent.error.clone();
        record.improved = agent.improved;
        record.agent_used_llm = agent.used_llm;
        record.agent_page_relevant = agent.page_relevant;
        if let Some(e) = agent.error {
            errors.push(format!("agent: {e}"));
        }
        if let Ok(store) = state.store.lock() {
            store.audit_log(
                "live-feedback",
                "dislike",
                &format!(
                    "query={:?} external_query={:?} external_results={} crawler_added={} attempted={} indexed={} improved={} agent_llm={}",
                    query,
                    record.external_query,
                    record.external_results,
                    record.crawler_added,
                    record.attempted,
                    record.indexed,
                    record.improved,
                    record.agent_used_llm
                ),
            );
        }
    }
    if !errors.is_empty() {
        record.error = errors.join("; ");
        out.error = Some(record.error.clone());
    }
    out.took_ms = t0.elapsed().as_millis() as u64;
    record.took_ms = out.took_ms;
    let logged = {
        let _guard = state
            .feedback_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        live_feedback::append_record(&csv_path, &record).is_ok()
    };
    out.logged = logged;
    out.ok = logged;
    if !logged {
        let msg = "failed to append live_feedback.csv".to_string();
        out.error = Some(match out.error {
            Some(prev) => format!("{prev}; {msg}"),
            None => msg,
        });
    }
    out
}

#[derive(Deserialize)]
pub struct LiveFeedbackIn {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub vote: String,
    #[serde(default)]
    pub results: Vec<live_feedback::FeedbackResultItem>,
    #[serde(default)]
    pub page: usize,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub safe_search: Option<String>,
}

async fn api_live_feedback(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(input): Json<LiveFeedbackIn>,
) -> Response {
    let query = live_feedback::clean_text(&input.query, 300);
    if query.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "عبارت جستجو خالی است.");
    }
    let vote = input.vote.trim().to_ascii_lowercase();
    if vote != "like" && vote != "dislike" {
        return json_error(
            StatusCode::BAD_REQUEST,
            "رأی نامعتبر است؛ like یا dislike لازم است.",
        );
    }
    let (key, _) = identity_key(&state, &headers);
    let page = input.page.min(1000);
    let section = if input.section.trim() == "news" {
        "news".to_string()
    } else {
        "all".to_string()
    };
    let safe_search =
        state.resolve_safe_search(parse_safe_search_param(input.safe_search.as_ref()));
    let mut results = live_feedback::sanitize_results(input.results);
    // If a dislike arrives without a result snapshot, reconstruct the current
    // local top results so the CSV still records what the user disliked.
    if results.is_empty() && vote == "dislike" {
        let idx = state.index.read().await;
        let pass = local_search_pass(&idx, &query, 10, "relevance", "all", safe_search);
        results = pass
            .hits
            .iter()
            .take(10)
            .enumerate()
            .map(|(i, (pos, _))| {
                let d = &idx.docs()[*pos];
                live_feedback::FeedbackResultItem {
                    rank: i + 1,
                    title: live_feedback::clean_text(&d.title, 240),
                    url: d.url.clone(),
                    domain: d.domain.clone(),
                }
            })
            .collect();
    }
    let out = run_live_feedback(
        &state,
        &key,
        &query,
        &vote,
        results,
        page,
        &section,
        safe_search,
    )
    .await;
    Json(out).into_response()
}

/// Return the caller's recent live-feedback rows from the CSV user log.
async fn api_live_feedback_log(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(p): Query<HashMap<String, String>>,
) -> Json<Value> {
    let (key, _) = identity_key(&state, &headers);
    let limit = p
        .get("limit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, 200);
    let path = state.data_dir.join(live_feedback::FEEDBACK_FILE);
    let (total, rows) = live_feedback::recent_user_rows(&path, &key, limit);
    Json(json!({
        "ok": true,
        "total": total,
        "entries": rows,
    }))
}

async fn run_search(
    state: &AppState,
    q: &str,
    limit: usize,
    page: usize,
    sort: &str,
    section: &str,
    ai_sort_requested: bool,
    safe_search: bool,
) -> SearchOut {
    let t0 = std::time::Instant::now();
    let mut idx = state.index.read().await;
    let mut intel = idx.analyze_query(q);
    // Fetch a wide window (page depth + headroom) then slice, so `count`
    // approximates the true total up to the window cap. The news section
    // filters the wider window down to actual news articles.
    let fetch = if section == "news" {
        500
    } else {
        ((page + 1) * limit).max(100).min(500)
    };
    let first = local_search_pass(&idx, q, fetch, sort, section, safe_search);
    let mut hits = first.hits;
    let mut terms = first.terms;
    let mut auto_corrected_query = first.auto_corrected_query;
    // AI sorting: after the normal search algorithm, hand the top 50
    // results (as JSON: index/title/url/domain/snippet) to the model, receive
    // an ordered JSON permutation, and reorder the result window before
    // facets/results/pagination are built. The model also judges whether the
    // first-page results are relevant; when it reports they are off-topic (or
    // requests the `external_web_search` tool), the keyless external-search
    // rescue runs, indexes new pages, and the local search + AI sort are run
    // again over the refreshed index (max one rescue per request). The index
    // lock is released during every network call.
    let mut ai_sorted = false;
    let mut ai_sort_used_llm = false;
    let mut ai_sort_took_ms = 0u64;
    let mut ai_sort_error: Option<String> = None;
    let mut web_rescue: Option<search_rescue::WebRescueOut> = None;
    if ai_sort_requested {
        // The LLM assessment is optional: when the search agent or AI sorting
        // is disabled (startup flag or live admin override), a deterministic
        // quality gate + lexical re-ranker runs and still triggers the
        // keyless external-search/crawl rescue when rescue is enabled.
        let search_agent_on = state.effective_search_agent();
        let ai_sort_on = state.effective_ai_sort();
        let rescue_on = state.effective_rescue();
        let llm_sort_available = search_agent_on && ai_sort_on;
        let fallback_note = if !search_agent_on {
            Some("search agent disabled; used deterministic sorter + external rescue".into())
        } else if !ai_sort_on {
            Some("AI sorting disabled by server configuration; used deterministic sorter + external rescue".into())
        } else {
            None
        };
        let sort_timeout = state.ai.config.sort_timeout_secs;
        let min_results = state.ai.config.rescue_min_results;
        let mut rescued = false;
        loop {
            let n = hits.len().min(ai_sort::AI_SORT_MAX_CANDIDATES);
            if hits.is_empty() {
                // Zero local hits: skip the LLM verdict and go straight to
                // the keyless external web-search rescue (max once, with a
                // per-query cooldown when rescue doesn't yield local hits).
                if !rescued && rescue_on && !rescue_cooling(state, q) {
                    if let Some(ext_q) = search_rescue::external_query(q, None) {
                        drop(idx);
                        let outcome = perform_web_rescue(state, &ext_q, safe_search).await;
                        let added = outcome.indexed > 0;
                        web_rescue = Some(outcome);
                        idx = state.index.read().await;
                        if added {
                            rescued = true;
                            intel = idx.analyze_query(q);
                            let p = local_search_pass(&idx, q, fetch, sort, section, safe_search);
                            hits = p.hits;
                            terms = p.terms;
                            auto_corrected_query = p.auto_corrected_query;
                            if !hits.is_empty() {
                                continue;
                            }
                        }
                    }
                }
                if rescued || web_rescue.is_some() {
                    mark_rescue_cooldown(state, q);
                }
                break;
            }
            let candidates = build_sort_candidates(&idx, &hits, n);
            // Strict deterministic Google-level quality gate: sparse result
            // pages or weak/incidental subject coverage always trigger the
            // keyless external search + crawl/index rescue.
            let quality = ai_sort::heuristic_quality(q, &candidates, min_results);
            // Stable cache key: query + FNV hash of candidate URLs.
            let cache_key = sort_cache_key(&state.ai.config.model, q, &candidates, safe_search);
            let cached: Option<ai_sort::SortAssessment> = if llm_sort_available {
                state
                    .store
                    .lock()
                    .ok()
                    .and_then(|store| store.get_ai_cache(&cache_key))
                    .and_then(|(answer, _)| {
                        serde_json::from_str::<ai_sort::SortAssessment>(&answer).ok()
                    })
                    .filter(|a| ai_sort::validate_order(&a.order, n))
            } else {
                None
            };
            let index_len = idx.len();
            let t_sort = std::time::Instant::now();
            let (mut assessment, used_llm, err) = if let Some(mut a) = cached {
                // Merge deterministic classifier flags so older cache rows and
                // classifier-only unsafe candidates are still tagged.
                for p in ai_sort::detect_unsafe_candidates(&candidates) {
                    if !a.unsafe_indices.contains(&p) {
                        a.unsafe_indices.push(p);
                    }
                }
                a.unsafe_indices.sort();
                (a, true, None)
            } else if llm_sort_available {
                // Release the index read lock while the model call runs.
                drop(idx);
                let (mut a, used_llm, err) = ai_sort::assess_candidates_safe(
                    &state.ai.config,
                    q,
                    &candidates,
                    sort_timeout,
                    safe_search,
                )
                .await;
                if a.page_relevant.is_none() {
                    a.page_relevant = Some(ai_sort::heuristic_relevance(q, &candidates));
                }
                if used_llm {
                    if let Ok(store) = state.store.lock() {
                        if let Ok(serialized) = serde_json::to_string(&a) {
                            store.put_ai_cache(&cache_key, &serialized, "[]");
                        }
                    }
                }
                idx = state.index.read().await;
                (a, used_llm, err)
            } else {
                (
                    ai_sort::heuristic_assessment_safe(q, &candidates, safe_search),
                    false,
                    None,
                )
            };
            assessment.unsafe_indices.sort();
            assessment.unsafe_indices.dedup();
            ai_sort_took_ms += t_sort.elapsed().as_millis() as u64;
            if idx.len() != index_len {
                ai_sort_error =
                    Some("index changed during AI sorting; kept algorithm order".into());
                break;
            }
            // Tag every AI/classifier-flagged unsafe candidate in the live
            // index, docs.json and SQLite (`docs.unsafe=1`). Newly tagged
            // documents are persisted once; already tagged docs are cheap.
            let mut newly_unsafe_urls: Vec<String> = Vec::new();
            for &ci in &assessment.unsafe_indices {
                if let Some((pos, _)) = hits.get(ci) {
                    if let Some(doc) = idx.docs().get(*pos) {
                        if !doc.unsafe_flag && !newly_unsafe_urls.contains(&doc.url) {
                            newly_unsafe_urls.push(doc.url.clone());
                        }
                    }
                }
            }
            if !newly_unsafe_urls.is_empty() {
                if let Ok(store) = state.store.lock() {
                    let _ = store.mark_docs_unsafe(&newly_unsafe_urls);
                }
                drop(idx);
                {
                    let mut idx_w = write_index(state).await;
                    for &ci in &assessment.unsafe_indices {
                        if let Some((pos, _)) = hits.get(ci) {
                            if let Some(doc) = idx_w.docs_mut().get_mut(*pos) {
                                doc.unsafe_flag = true;
                            }
                        }
                    }
                }
                {
                    let _persist = state.persist_lock.lock().await;
                    let idx_r = state.index.read().await;
                    let _ = block_cpu(|| write_docs_json(&state.data_dir, idx_r.docs()));
                    drop(idx_r);
                }
                if let Ok(mut seen) = state.last_seen.lock() {
                    *seen = file_stamp(&state.data_dir);
                }
                idx = state.index.read().await;
            }
            let relevant = assessment
                .page_relevant
                .unwrap_or_else(|| ai_sort::heuristic_relevance(q, &candidates));
            // Trigger external search when the model/heuristic judges the
            // page irrelevant OR the strict deterministic gate finds the
            // results below Google-level quality (e.g. too few results).
            let needs_rescue = !relevant || !quality.passed;
            if needs_rescue && !rescued && rescue_on && !rescue_cooling(state, q) {
                if let Some(ext_q) =
                    search_rescue::external_query(q, assessment.search_query.as_deref())
                {
                    drop(idx);
                    let outcome = perform_web_rescue(state, &ext_q, safe_search).await;
                    let added = outcome.indexed > 0;
                    web_rescue = Some(outcome);
                    idx = state.index.read().await;
                    if added {
                        rescued = true;
                        intel = idx.analyze_query(q);
                        let p = local_search_pass(&idx, q, fetch, sort, section, safe_search);
                        hits = p.hits;
                        terms = p.terms;
                        auto_corrected_query = p.auto_corrected_query;
                        if hits.is_empty() {
                            mark_rescue_cooldown(state, q);
                            break;
                        }
                        continue;
                    }
                    mark_rescue_cooldown(state, q);
                }
            }
            if rescued && needs_rescue {
                // Rescue already ran but the refreshed page is still below
                // the quality bar: cool down so retries don't re-crawl endlessly.
                mark_rescue_cooldown(state, q);
            }
            let take_n = n.min(hits.len());
            let top: Vec<(usize, f64)> = hits.drain(..take_n).collect();
            // When Safe Search is on, the flagged candidates are removed from
            // the visible ordering; when off they stay (still tagged in DB).
            let exclude: Vec<usize> = if safe_search {
                assessment.unsafe_indices.clone()
            } else {
                Vec::new()
            };
            let ordered = ai_sort::apply_order_excluding(top, &assessment.order, &exclude);
            if safe_search {
                hits.retain(|(pos, _)| !idx.docs()[*pos].unsafe_flag);
            }
            hits.splice(0..0, ordered);
            ai_sorted = true;
            ai_sort_used_llm = used_llm;
            ai_sort_error = err.or_else(|| fallback_note.clone());
            break;
        }
    }
    // Facets over the whole fetched window (not just the current page) so the
    // filter chips stay stable while paging.
    let mut topic_map: HashMap<String, usize> = HashMap::new();
    let mut lang_map: HashMap<String, usize> = HashMap::new();
    let mut domain_map: HashMap<String, usize> = HashMap::new();
    let mut year_map: HashMap<String, usize> = HashMap::new();
    for (pos, _) in &hits {
        let doc = &idx.docs()[*pos];
        let topic = idx.doc_topic(*pos);
        if !topic.is_empty() {
            *topic_map.entry(topic.to_string()).or_insert(0) += 1;
        }
        if !doc.lang.is_empty() {
            *lang_map.entry(doc.lang.clone()).or_insert(0) += 1;
        }
        *domain_map.entry(doc.domain.clone()).or_insert(0) += 1;
        if doc.published_at.len() >= 4 {
            let y = &doc.published_at[..4];
            if y.chars().all(|c| c.is_ascii_digit()) {
                *year_map.entry(y.to_string()).or_insert(0) += 1;
            }
        }
    }
    let top_facets = |m: HashMap<String, usize>, n: usize| -> Vec<FacetCount> {
        let mut v: Vec<FacetCount> = m
            .into_iter()
            .map(|(value, count)| FacetCount { value, count })
            .collect();
        v.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.value.cmp(&b.value)));
        v.truncate(n);
        v
    };
    let facets = SearchFacets {
        topics: top_facets(topic_map, 10),
        languages: top_facets(lang_map, 6),
        domains: top_facets(domain_map, 8),
        years: top_facets(year_map, 6),
    };
    let suggestions: Vec<String> = idx
        .suggest(q, 6)
        .into_iter()
        .filter(|s| !s.eq_ignore_ascii_case(q.trim()))
        .collect();
    let mut results = Vec::new();
    let mut page_doc_idxs: Vec<usize> = Vec::new();
    for (offset, (doc_idx, score)) in hits.iter().skip(page * limit).take(limit).enumerate() {
        let doc = &idx.docs()[*doc_idx];
        page_doc_idxs.push(*doc_idx);
        results.push(SearchHitOut {
            title: doc.title.clone(),
            url: doc.url.clone(),
            domain: doc.domain.clone(),
            lang: doc.lang.clone(),
            published_at: doc.published_at.clone(),
            snippet_html: idx.snippet_for(*doc_idx, &terms),
            score: *score,
            topic: idx.doc_topic(*doc_idx).to_string(),
            rank: page * limit + offset + 1,
            sitelinks: Vec::new(),
        });
    }

    // Google-style sitelinks, navigational intent only:
    // - candidate is a homepage whose identity the query targets (brand token
    //   in query, or all terms in homepage TITLE). Content queries that
    //   an article merely covers ("rattle", a phone model, a topic) NEVER
    //   trigger sitelinks — the specific article page ranks instead.
    // - candidates are scanned over the full index, not just this page:
    //   for a brand query every page of the site contains the brand, so the
    //   homepage can rank below the page window on raw BM25 — we pull it in.
    // - at most ONE rich result per page: brand match tier first, then most
    //   popular domain (largest indexed domain), then hit score.
    // - identity-only (non-brand) candidates must already be the #1 hit;
    //   brand queries always win (navigational intent).
    // - the rich result is promoted to the top; other same-domain results
    //   on the page are collapsed into it.
    let domain_counts: HashMap<String, usize> = idx.domain_counts().into_iter().collect();
    let hit_score: HashMap<usize, f64> = hits.iter().cloned().collect();
    let mut best: Option<(bool, usize, f64, usize, String, Vec<SitelinkOut>)> = None;
    // Rich results only ever appear on the first page (like Google).
    for (doc_pos, doc) in idx.docs().iter().enumerate().filter(|_| page == 0) {
        if ai_sorted {
            // AI sorting is the final re-ranker; do not override its top order.
            break;
        }
        if !is_homepage(doc) || !sitelinks_eligible(doc, &terms) {
            continue;
        }
        let brand = idx.brand_match_in_corpus(doc, &terms);
        let score = hit_score.get(&doc_pos).copied().unwrap_or(0.0);
        if !brand {
            // Identity-only candidates must already BE the #1 hit overall;
            // otherwise we would distort ranking for a mere title-word overlap.
            if hits.first().map(|h| h.0) != Some(doc_pos) {
                continue;
            }
        }
        let links = idx.sitelinks_for(&doc.domain, doc.id, &terms, 8);
        if links.len() < 2 {
            continue;
        }
        let popularity = domain_counts.get(&doc.domain).copied().unwrap_or(0);
        let cand = (
            brand,
            popularity,
            score,
            doc_pos,
            doc.domain.clone(),
            links
                .into_iter()
                .map(|l| SitelinkOut { title: l.title, url: l.url, description: l.description })
                .collect(),
        );
        let replace = match &best {
            None => true,
            Some(b) => (cand.0, cand.1, cand.2) > (b.0, b.1, b.2),
        };
        if replace {
            best = Some(cand);
        }
    }
    if let Some((_, _, _, doc_pos, domain, links)) = best {
        let mut rich = if let Some(pos) = page_doc_idxs.iter().position(|&i| i == doc_pos) {
            results.remove(pos)
        } else {
            let doc = &idx.docs()[doc_pos];
            SearchHitOut {
                title: doc.title.clone(),
                url: doc.url.clone(),
                domain: doc.domain.clone(),
                lang: doc.lang.clone(),
                published_at: doc.published_at.clone(),
                snippet_html: idx.snippet_for(doc_pos, &terms),
                score: hit_score.get(&doc_pos).copied().unwrap_or(0.0),
                topic: idx.doc_topic(doc_pos).to_string(),
                rank: 1,
                sitelinks: Vec::new(),
            }
        };
        rich.sitelinks = links;
        results.retain(|r| r.domain != domain);
        results.insert(0, rich);
    }

    // "Did you mean": whenever a query word is not in the vocabulary and a
    // close correction exists that actually returns results. (Shown even
    // when the OR-fallback still returned hits for the known words.)
    let did_you_mean = auto_corrected_query.or_else(|| {
        idx.correct_query(q).filter(|fixed| {
            fixed != q && !idx.search(fixed, 1).is_empty()
        })
    });
    let related_searches = if page == 0 {
        idx.related_searches_for_hits(q, &hits, 6)
    } else {
        Vec::new()
    };
    let out = SearchOut {
        query: q.to_string(),
        count: hits.len(),
        page,
        total_pages: (hits.len() + limit.max(1) - 1) / limit.max(1),
        took_ms: t0.elapsed().as_millis() as u64,
        sort: if sort == "newest" { "newest".into() } else { "relevance".into() },
        section: section.to_string(),
        intent: intel.intent.map(|i| format!("{:?}", i).to_lowercase()).unwrap_or_else(|| "unknown".into()),
        intent_label: intel.intent.map(|i| i.fa()).unwrap_or("نامشخص").to_string(),
        lang: intel.lang.clone(),
        topic: intel.topic.clone(),
        transliteration: intel.transliteration.clone(),
        has_operator: intel.has_operator,
        is_question: intel.is_question,
        facets,
        suggestions,
        did_you_mean,
        related_searches,
        ai_sorted,
        ai_sort_used_llm,
        ai_sort_took_ms,
        ai_sort_error,
        web_rescue,
        safe_search,
        results,
    };
    drop(idx);
    if page == 0 && !q.trim().is_empty() {
        if let Ok(store) = state.store.lock() {
            store.log_search(q, out.count);
        }
    }
    out
}

/// Find http(s) URLs or bare domain/path tokens in free-form user text.
/// Deterministic (no AI), bounded to 5 unique URLs.
fn extract_suggested_urls(message: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |raw: &str| {
        let mut t = raw.trim().to_string();
        while t
            .chars()
            .last()
            .map(|c| matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '»' | '"' | '\''))
            .unwrap_or(false)
        {
            t.pop();
        }
        let t = t.trim_start_matches('(').trim_start_matches('[').trim_start_matches('"');
        if t.is_empty() {
            return;
        }
        let with_scheme = if t.starts_with("http://") || t.starts_with("https://") {
            t.to_string()
        } else {
            // Bare domain/path: require a dot and a plausible host label.
            let host = t.split('/').next().unwrap_or("");
            if !host.contains('.')
                || host.starts_with('.')
                || host.ends_with('.')
                || host.len() < 4
                || host.chars().any(|c| c.is_whitespace())
            {
                return;
            }
            format!("https://{t}")
        };
        let Ok(parsed) = reqwest::Url::parse(&with_scheme) else {
            return;
        };
        if !crate::fetch::is_allowed_public_url(&parsed) {
            return;
        }
        let Some(host) = parsed.host_str() else {
            return;
        };
        if !host.contains('.') {
            return;
        }
        let normalized = parsed.to_string();
        if !out.iter().any(|u| u == &normalized) && out.len() < 5 {
            out.push(normalized);
        }
    };
    // 1) explicit schemes (scan URL-ish runs bounded by whitespace).
    for token in message.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        if let Some(pos) = lower.find("http://").or_else(|| lower.find("https://")) {
            push(&token[pos..]);
        }
    }
    // 2) bare domains such as example.ir or www.example.com/path.
    for token in message.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| {
            matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | '«' | '»' | '"' | '\'' | ',' | '،' | ';' | '؛')
        });
        if cleaned.contains('.') && !cleaned.to_ascii_lowercase().contains("://") {
            push(cleaned);
        }
    }
    out
}

#[derive(Deserialize)]
pub struct SuggestSiteIn {
    #[serde(default)]
    message: String,
    #[serde(default)]
    url: String,
}

/// Footer "suggest a site" action: logged-in users send a message containing
/// a link; the crawl-management agent's frontier receives it as a high-priority
/// `user-suggest` row for the next auto-crawl round. Deterministic URL
/// extraction is used so this works even when every AI flag is off.
async fn api_suggest_site(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(input): Json<SuggestSiteIn>,
) -> Response {
    let Some(user) = current_user(&state, &headers) else {
        return json_error(StatusCode::UNAUTHORIZED, "برای پیشنهاد سایت وارد حساب شوید.");
    };
    let message = format!("{} {}", input.message, input.url).trim().to_string();
    if message.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "متن پیام یا نشانی سایت لازم است.");
    }
    let urls = extract_suggested_urls(&message);
    if urls.is_empty() {
        return json_error(
            StatusCode::BAD_REQUEST,
            "در پیام شما نشانی معتبری پیدا نشد. نمونه: https://example.ir",
        );
    }
    let (user_key, _) = identity_key(&state, &headers);
    let mut queued: Vec<String> = Vec::new();
    let mut domains: Vec<String> = Vec::new();
    for url in urls {
        let Ok(parsed) = reqwest::Url::parse(&url) else {
            continue;
        };
        if !crate::fetch::is_allowed_public_url(&parsed) {
            continue;
        }
        let Some(host) = parsed.host_str() else {
            continue;
        };
        let domain = host.trim_start_matches("www.").to_lowercase();
        if let Ok(store) = state.store.lock() {
            if store.queue_suggest(&url, &domain, 950.0).is_ok() {
                store.record_suggestion(&user_key, &user.username, &url, &domain, &message);
                if !domains.contains(&domain) {
                    domains.push(domain.clone());
                }
                queued.push(url);
            }
        }
    }
    if queued.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "افزودن نشانی به صف خزش انجام نشد.");
    }
    // Kick the crawl-management agent immediately instead of waiting for the
    // next scheduled loop tick; the crawl lock serializes it safely.
    {
        let st = state.clone();
        tokio::spawn(async move {
            let _ = auto_crawl_tick(&st, 3).await;
        });
    }
    eprintln!(
        "crawl-agent: user {} suggested {} URL(s) for the next round: {}",
        user.username,
        queued.len(),
        queued.join(", ")
    );
    Json(json!({
        "ok": true,
        "queued": queued,
        "domains": domains,
        "user": user.username,
        "priority": 950,
        "message": "نشانی به صف خزش برای نوبت بعدی اضافه شد.",
    }))
    .into_response()
}

/// Current user's suggested URLs with their live crawl status.
async fn api_suggest_site_list(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    let Some(user) = current_user(&state, &headers) else {
        return json_error(StatusCode::UNAUTHORIZED, "برای دیدن پیشنهادها وارد حساب شوید.");
    };
    let user_key = format!("u{}", user.id);
    let items = state
        .store
        .lock()
        .map(|st| st.suggestions_for(&user_key, 12))
        .unwrap_or_default();
    let queue = state
        .store
        .lock()
        .map(|st| st.queue_counts())
        .unwrap_or_default();
    Json(json!({
        "ok": true,
        "items": items,
        "queue": {
            "pending": queue.pending,
            "in_progress": queue.in_progress,
            "crawled": queue.crawled,
            "failed": queue.failed,
        },
        "auto_crawl": state.auto_crawl.load(std::sync::atomic::Ordering::Relaxed),
    }))
    .into_response()
}

async fn api_search(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(p): Query<SearchParams>,
) -> Json<SearchOut> {
    let q = p.q.unwrap_or_default();
    let limit = p.limit.unwrap_or(20).min(100);
    let sort = p.sort.unwrap_or_else(|| "relevance".into());
    let section = p
        .section
        .or(p.tab.filter(|t| t == "sites"))
        .unwrap_or_else(|| "all".into());
    let ai_sort = p
        .ai_sort
        .as_deref()
        .map(parse_bool_flag)
        .unwrap_or(false);
    let safe_requested = parse_safe_search_param(p.safe_search.as_ref());
    let safe_search = state.resolve_safe_search(safe_requested);
    let page = p.page.unwrap_or(0);
    let out = run_search(&state, &q, limit, page, &sort, &section, ai_sort, safe_search).await;
    // Record the query in the per-user/guest search history (first page only).
    if page == 0 && !q.trim().is_empty() && !q.trim().starts_with("site:") {
        let (key, _) = identity_key(&state, &headers);
        if let Ok(store) = state.store.lock() {
            store.log_user_search(&key, &q);
        }
    }
    Json(out)
}

#[derive(Deserialize)]
pub struct AiSortIn {
    #[serde(default)]
    query: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    results: Vec<ai_sort::SortCandidate>,
    #[serde(default)]
    timeout_secs: Option<u64>,
    #[serde(default)]
    safe_search: Option<String>,
}

/// Standalone AI sorting endpoint: receives `{query, results:[…]}` JSON (up to
/// the top 50) and returns the same JSON objects reordered by relevance plus
/// the ordered 1-based indices (`order`). Falls back gracefully to a
/// deterministic lexical ordering when the LLM endpoint is unavailable.
async fn api_ai_sort(
    State(state): State<Arc<AppState>>,
    Json(input): Json<AiSortIn>,
) -> Json<ai_sort::SortOut> {
    let query = if input.query.trim().is_empty() {
        input.q.trim().to_string()
    } else {
        input.query.trim().to_string()
    };
    let mut candidates = input.results;
    candidates.truncate(ai_sort::AI_SORT_MAX_CANDIDATES);
    for (i, c) in candidates.iter_mut().enumerate() {
        if c.index == 0 {
            c.index = i + 1;
        }
    }
    let t0 = std::time::Instant::now();
    let timeout = input
        .timeout_secs
        .unwrap_or(state.ai.config.sort_timeout_secs)
        .clamp(3, 120);
    let safe_search = state.resolve_safe_search(parse_safe_search_param(input.safe_search.as_ref()));
    let (mut assessment, used_llm, error) = if !state.effective_search_agent() {
        (
            ai_sort::heuristic_assessment_safe(&query, &candidates, safe_search),
            false,
            Some("search agent disabled; enable it with --search-agent or admin settings".to_string()),
        )
    } else if !state.effective_ai_sort() {
        (
            ai_sort::heuristic_assessment_safe(&query, &candidates, safe_search),
            false,
            Some("AI sorting disabled by server configuration".to_string()),
        )
    } else {
        ai_sort::assess_candidates_safe(&state.ai.config, &query, &candidates, timeout, safe_search)
            .await
    };
    assessment.unsafe_indices.sort();
    assessment.unsafe_indices.dedup();
    let unsafe_order: Vec<usize> = assessment
        .unsafe_indices
        .iter()
        .filter_map(|&pos| candidates.get(pos).map(|c| c.index))
        .collect();
    let exclude: Vec<usize> = if safe_search {
        assessment.unsafe_indices.clone()
    } else {
        Vec::new()
    };
    let sorted = ai_sort::apply_order_excluding(candidates, &assessment.order, &exclude);
    let order: Vec<usize> = sorted.iter().map(|c| c.index).collect();
    Json(ai_sort::SortOut {
        order,
        results: sorted,
        used_llm,
        took_ms: t0.elapsed().as_millis() as u64,
        error,
        unsafe_order,
    })
}

/// Search history for the current user (or guest cookie identity).
async fn api_history(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Json<Value> {
    let (key, user) = identity_key(&state, &headers);
    let items = state
        .store
        .lock()
        .map(|st| st.recent_user_searches(&key, 20))
        .unwrap_or_default();
    Json(json!({
        "ok": true,
        "items": items,
        "authenticated": user.is_some(),
    }))
}

/// Delete one history query (`?q=...`) or the whole history (no `q`).
async fn api_history_delete(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(p): Query<HashMap<String, String>>,
) -> Json<Value> {
    let (key, _) = identity_key(&state, &headers);
    let q = p
        .get("q")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let removed = state
        .store
        .lock()
        .map(|st| st.delete_user_search(&key, q.as_deref()))
        .is_ok();
    Json(json!({ "ok": removed }))
}

async fn api_suggest(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Json<Vec<String>> {
    let q = p.get("q").cloned().unwrap_or_default();
    let idx = state.index.read().await;
    Json(idx.suggest(&q, 8))
}

/// OpenSearch suggestions format: `[query, [suggestions…], [], []]`.
async fn api_suggest_os(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Json<serde_json::Value> {
    let q = p.get("q").cloned().unwrap_or_default();
    let items = {
        let idx = state.index.read().await;
        idx.suggest(&q, 8)
    };
    Json(serde_json::json!([q, items, [], []]))
}

async fn api_trending(State(state): State<Arc<AppState>>) -> Json<Vec<String>> {
    // Recent user searches from SQLite first, then corpus hot terms.
    let mut out = state
        .store
        .lock()
        .map(|s| s.popular_queries(8))
        .unwrap_or_default();
    {
        let idx = state.index.read().await;
        for t in idx.trending(12) {
            if out.len() >= 8 {
                break;
            }
            if !out.iter().any(|x| x == &t) {
                out.push(t);
            }
        }
    }
    out.truncate(8);
    Json(out)
}

#[derive(Serialize)]
pub struct DomainStat {
    domain: String,
    docs: usize,
}

#[derive(Serialize)]
pub struct StatsOut {
    docs: usize,
    domains: Vec<DomainStat>,
    total_body_chars: usize,
    /// Automatically learned vocabulary size (unique terms).
    vocabulary: usize,
    /// Learned association edges (term -> related term).
    learned_edges: usize,
    queue_pending: usize,
    queue_crawled: usize,
    queue_failed: usize,
    auto_crawl: bool,
}

async fn api_stats(State(state): State<Arc<AppState>>) -> Json<StatsOut> {
    let (docs, domains, total_body_chars, vocabulary, learned_edges) = {
        let idx = state.index.read().await;
        (
            idx.len(),
            idx.domain_counts()
                .into_iter()
                .map(|(domain, docs)| DomainStat { domain, docs })
                .collect(),
            idx.docs().iter().map(|d| d.body.chars().count()).sum(),
            idx.vocabulary_len(),
            idx.learned_edge_count(),
        )
    };
    let counts = state
        .store
        .lock()
        .map(|s| s.queue_counts())
        .unwrap_or_default();
    Json(StatsOut {
        docs,
        domains,
        total_body_chars,
        vocabulary,
        learned_edges,
        queue_pending: counts.pending,
        queue_crawled: counts.crawled,
        queue_failed: counts.failed,
        auto_crawl: state.auto_crawl.load(Ordering::Relaxed),
    })
}

#[derive(Serialize)]
pub struct HomeStats {
    docs: usize,
    domains: usize,
    vocabulary: usize,
    learned_edges: usize,
    queue_pending: usize,
    queue_crawled: usize,
    queue_failed: usize,
    total_body_chars: usize,
}

#[derive(Serialize)]
pub struct HomePost {
    title: String,
    url: String,
    domain: String,
    snippet: String,
    topic: String,
    published_at: String,
    lang: String,
}

#[derive(Serialize)]
pub struct HomeDomain {
    domain: String,
    docs: usize,
    topic: String,
}

#[derive(Serialize)]
pub struct HomeOut {
    stats: HomeStats,
    recent_posts: Vec<HomePost>,
    top_domains: Vec<HomeDomain>,
    languages: Vec<FacetCount>,
}

fn date_like(s: &str) -> bool {
    let t = s.trim();
    let n = t.chars().count();
    if !(8..=40).contains(&n) {
        return false;
    }
    let first = t.chars().next().map(|c| c.is_numeric()).unwrap_or(false);
    first && (t.contains('-') || t.contains('/'))
}

async fn api_home(State(state): State<Arc<AppState>>) -> Response {
    const HOME_TTL: std::time::Duration = std::time::Duration::from_secs(20);
    if let Ok(guard) = state.home_cache.lock() {
        if let Some((at, val)) = guard.as_ref() {
            if at.elapsed() < HOME_TTL {
                return Json(val.clone()).into_response();
            }
        }
    }
    let out = compute_home(&state).await;
    if let Ok(val) = serde_json::to_value(&out) {
        if let Ok(mut guard) = state.home_cache.lock() {
            *guard = Some((std::time::Instant::now(), val.clone()));
        }
        return Json(val).into_response();
    }
    Json(out).into_response()
}

async fn compute_home(state: &Arc<AppState>) -> HomeOut {
    let (stats, recent_posts, top_domains, languages) = {
        let idx = state.index.read().await;
        let docs = idx.docs();
        let mut domains: HashSet<String> = HashSet::new();
        let mut body_chars = 0usize;
        let mut lang_map: HashMap<String, usize> = HashMap::new();
        let mut dom_map: HashMap<String, (usize, String)> = HashMap::new();
        let mut candidates: Vec<(bool, String, usize, HomePost)> = Vec::new();
        let mut safe_docs = 0usize;
        for (pos, doc) in docs.iter().enumerate() {
            if doc.unsafe_flag || is_low_value_doc(doc) {
                continue;
            }
            safe_docs += 1;
            let dom = doc.domain.trim_start_matches("www.").to_lowercase();
            if matches!(dom.as_str(), "example.org" | "example.com" | "example.net") {
                continue;
            }
            domains.insert(dom.clone());
            body_chars += doc.body.chars().count();
            if !doc.lang.is_empty() {
                *lang_map.entry(doc.lang.clone()).or_insert(0) += 1;
            }
            let topic = idx.doc_topic(pos).to_string();
            let entry = dom_map.entry(dom.clone()).or_insert((0, topic.clone()));
            entry.0 += 1;
            if entry.1.is_empty() && !topic.is_empty() {
                entry.1 = topic.clone();
            }
            // "Magazine" feed: specific article pages, not homepages.
            if is_homepage(doc) || doc.title.trim().chars().count() < 8 {
                continue;
            }
            let body_trim = doc.body.trim();
            if body_trim.chars().count() < 80 && doc.meta_desc.trim().is_empty() {
                continue;
            }
            // Magazine feed should show articles, not site furniture.
            let title_meta = format!("{} {}", doc.title, doc.url).to_lowercase();
            let utility = [
                "آرشیو", "تماس با ما", "درباره ما", "دربارهٔ ما", "منشور", "حریم خصوصی",
                "شرایط استفاده", "ثبت‌نام", "ثبت نام", "ورود به", "فرم تماس", "نقشه سایت",
                "archive", "contact us", "about us", "privacy policy", "terms of",
                "sign in", "sign up", "sitemap", "cookie", "دعوت به همکاری",
                "استخدام", "تبلیغات", "دربارۀ", "اساسنامه", "آیین‌نامه", "آیین نامه",
                "فرم استخدام", "همکاری با ما",
            ];
            let title_low = doc.title.trim().to_lowercase();
            let institution_prefix = [
                "دانشگاه ", "وزارت ", "پژوهشگاه", "فرهنگستان", "سازمان ", "معاونت ",
                "مرکز ", "انجمن ", "بنیاد ", "مؤسسه ", "موسسه ", "شورای ", "اداره ",
                "دبیرخانه", "استانداری", "فرمانداری", "شهرداری", "دانشکده ", "تاریخچه",
                "درباره", "معرفی سایت", "صفحه اصلی",
            ];
            if utility.iter().any(|u| title_meta.contains(u))
                || title_low.starts_with("home ")
                || title_low.starts_with("home -")
                || institution_prefix.iter().any(|p| title_low.starts_with(p))
                || title_low.contains("پرتال سازمانی")
                || dom.ends_with(".gov.ir")
            {
                continue;
            }
            let raw_snip = if !doc.meta_desc.trim().is_empty() {
                doc.meta_desc.trim().to_string()
            } else {
                body_trim.chars().take(180).collect()
            };
            let snippet = raw_snip.split_whitespace().collect::<Vec<_>>().join(" ");
            let snippet = if snippet.chars().count() > 180 {
                let mut cut: String = snippet.chars().take(177).collect();
                cut.push('…');
                cut
            } else {
                snippet
            };
            let has_date = date_like(&doc.published_at);
            let score_len = body_trim.chars().count().min(4000);
            candidates.push((
                has_date,
                if has_date { doc.published_at.clone() } else { String::new() },
                score_len,
                HomePost {
                    title: doc.title.trim().to_string(),
                    url: doc.url.clone(),
                    domain: dom,
                    snippet,
                    topic: topic.clone(),
                    published_at: doc.published_at.clone(),
                    lang: doc.lang.clone(),
                },
            ));
        }
        candidates.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| b.2.cmp(&a.2))
        });
        let mut recent_posts: Vec<HomePost> = Vec::new();
        let mut per_dom: HashMap<String, usize> = HashMap::new();
        for (_, _, _, post) in candidates {
            let c = per_dom.entry(post.domain.clone()).or_insert(0);
            if *c >= 2 {
                continue;
            }
            *c += 1;
            recent_posts.push(post);
            if recent_posts.len() >= 9 {
                break;
            }
        }
        let mut dom_list: Vec<HomeDomain> = dom_map
            .into_iter()
            .map(|(domain, (docs, topic))| HomeDomain { domain, docs, topic })
            .collect();
        dom_list.sort_by(|a, b| b.docs.cmp(&a.docs).then_with(|| a.domain.cmp(&b.domain)));
        dom_list.truncate(8);
        let mut lang_list: Vec<FacetCount> = lang_map
            .into_iter()
            .map(|(value, count)| FacetCount { value, count })
            .collect();
        lang_list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.value.cmp(&b.value)));
        lang_list.truncate(4);
        let stats = HomeStats {
            docs: safe_docs,
            domains: domains.len(),
            vocabulary: idx.vocabulary_len(),
            learned_edges: idx.learned_edge_count(),
            queue_pending: 0,
            queue_crawled: 0,
            queue_failed: 0,
            total_body_chars: body_chars,
        };
        (stats, recent_posts, dom_list, lang_list)
    };
    let counts = state
        .store
        .lock()
        .map(|s| s.queue_counts())
        .unwrap_or_default();
    let stats = HomeStats {
        queue_pending: counts.pending,
        queue_crawled: counts.crawled,
        queue_failed: counts.failed,
        ..stats
    };
    HomeOut {
        stats,
        recent_posts,
        top_domains,
        languages,
    }
}

#[derive(Serialize)]
pub struct HealthOut {
    status: &'static str,
    docs: usize,
    vocabulary: usize,
    learned_edges: usize,
    queue_pending: usize,
    auto_crawl: bool,
}

async fn health_out(state: &AppState, status: &'static str, docs: usize) -> HealthOut {
    let (vocabulary, learned_edges) = {
        let idx = state.index.read().await;
        (idx.vocabulary_len(), idx.learned_edge_count())
    };
    // Never block `/health` behind a long SQLite writer/checkpoint: try the
    // store lock once and fall back to the last crawl telemetry value.
    let queue_pending = state
        .store
        .try_lock()
        .map(|s| s.queue_counts().pending)
        .unwrap_or_else(|_| {
            state
                .crawl_status
                .lock()
                .map(|s| s.queue_pending)
                .unwrap_or(0)
        });
    HealthOut {
        status,
        docs,
        vocabulary,
        learned_edges,
        queue_pending,
        auto_crawl: state.auto_crawl.load(Ordering::Relaxed),
    }
}

async fn api_reload(State(state): State<Arc<AppState>>) -> Result<Json<HealthOut>, (StatusCode, String)> {
    let n = swap_from_disk(&state)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if let Ok(mut guard) = state.home_cache.lock() {
        *guard = None;
    }
    Ok(Json(health_out(&state, "reloaded", n).await))
}

async fn health(State(state): State<Arc<AppState>>) -> Json<HealthOut> {
    let n = {
        let idx = state.index.read().await;
        idx.len()
    };
    Json(health_out(&state, "ok", n).await)
}

/// Learned vocabulary/associations debug endpoint:
/// `/api/v1/learned?term=دیوار` -> df/cf + top related words (from SQLite);
/// `/api/v1/learned` -> totals only.
async fn api_learned(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Json<serde_json::Value> {
    let raw = p.get("term").cloned().unwrap_or_default();
    let term = tokenize(&raw).into_iter().next().unwrap_or_default();
    let store_guard = state.store.lock();
    let (vocab_total, edge_total) = store_guard
        .as_ref()
        .map(|s| (s.vocabulary_count(), s.edge_count()))
        .unwrap_or((0, 0));
    if term.is_empty() {
        return Json(serde_json::json!({
            "vocabulary": vocab_total,
            "learned_edges": edge_total,
        }));
    }
    let info = store_guard
        .as_ref()
        .ok()
        .and_then(|s| s.term_info(&term).ok().flatten());
    match info {
        Some((df, cf, related)) => {
            let rel: Vec<serde_json::Value> = related
                .into_iter()
                .map(|(t, w, co)| serde_json::json!({"term": t, "weight": w, "cooc": co}))
                .collect();
            Json(serde_json::json!({
                "vocabulary": vocab_total,
                "learned_edges": edge_total,
                "term": term,
                "found": true,
                "df": df,
                "cf": cf,
                "related": rel,
            }))
        }
        None => Json(serde_json::json!({
            "vocabulary": vocab_total,
            "learned_edges": edge_total,
            "term": term,
            "found": false,
            "related": [],
        })),
    }
}

/// Current background auto-crawl status + frontier/vocabulary counts.
async fn api_crawler(State(state): State<Arc<AppState>>) -> Json<AutoCrawlStatus> {
    Json(status_snapshot(&state).await)
}

/// Manually trigger one auto-crawl + word-learning cycle now.
async fn api_auto_crawl(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Json<AutoCrawlReport> {
    let batch = p
        .get("batch")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or_else(|| state.crawler_workers.workers.max(1))
        .clamp(1, state.crawler_workers.workers.max(1));
    Json(auto_crawl_tick(&state, batch).await)
}

#[derive(Deserialize)]
pub struct CrawlIn {
    url: String,
}

#[derive(Serialize)]
pub struct CrawlOut {
    id: usize,
    url: String,
    title: String,
}

async fn api_crawl(
    State(state): State<Arc<AppState>>,
    Json(input): Json<CrawlIn>,
) -> Result<Json<CrawlOut>, (StatusCode, String)> {
    let client = crawler::http_client();
    let new_id = {
        let idx = state.index.read().await;
        idx.docs().iter().map(|d| d.id + 1).max().unwrap_or(0)
    };
    let mut doc = crawler::crawl_url(&client, &input.url, new_id)
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, e))?;
    let out;
    let _persist = state.persist_lock.lock().await;
    let mut docs: Vec<Doc> = {
        let idx = state.index.read().await;
        idx.docs().to_vec()
    };
    // Upsert by final URL: re-crawling a page replaces it instead of
    // adding a duplicate result. `persist_lock` serializes writers, so the
    // id recomputation below stays consistent without a long write lock.
    if let Some(pos) = docs.iter().position(|d| d.url == doc.url) {
        let keep_id = docs[pos].id;
        doc.id = keep_id;
        docs[pos] = doc.clone();
    } else {
        doc.id = docs.iter().map(|d| d.id + 1).max().unwrap_or(0);
        docs.push(doc.clone());
    }
    out = CrawlOut { id: doc.id, url: doc.url.clone(), title: doc.title.clone() };
    let data_dir = state.data_dir.clone();
    let new_index = tokio::task::spawn_blocking(move || {
        save_docs(&data_dir, &docs)?;
        Ok::<Index, String>(Index::from_docs(docs))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    replace_index(&state, new_index).await;
    if let Ok(mut seen) = state.last_seen.lock() {
        *seen = file_stamp(&state.data_dir);
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct IndexSiteIn {
    pub url: String,
    #[serde(default)]
    pub max_pages: Option<usize>,
    #[serde(default)]
    pub depth: Option<usize>,
    #[serde(default)]
    pub delay_ms: Option<u64>,
    #[serde(default)]
    pub max_sitemaps: Option<usize>,
    #[serde(default)]
    pub max_per_section: Option<usize>,
}

/// Deep site indexing over HTTP: priority-ordered crawl seeded by homepage,
/// recursive sitemap, feeds, section hubs and pagination, then upsert into
/// the live index (hot-reload picks up the same saved corpus).
async fn api_index_site(
    State(state): State<Arc<AppState>>,
    Json(input): Json<IndexSiteIn>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let parsed = reqwest::Url::parse(&input.url)
        .map_err(|e| (StatusCode::BAD_REQUEST, format!("invalid url: {e}")))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err((StatusCode::BAD_REQUEST, "only http/https URLs".into()));
    }
    let max_pages = input.max_pages.unwrap_or(40).clamp(1, 500);
    let depth = input.depth.unwrap_or(4).min(6);
    let delay_ms = input.delay_ms.unwrap_or(120).min(5000);
    let cfg = crawler::CrawlConfig {
        max_pages,
        max_depth: depth,
        same_host_only: true,
        delay_ms,
        mode: 1,
        max_new_sites: 0,
        known_domains: HashSet::new(),
        known_urls: HashSet::new(),
        use_sitemap: true,
        use_feeds: true,
        max_sitemaps: input.max_sitemaps.unwrap_or(12).clamp(1, 40),
        respect_nofollow: false,
        max_links_per_page: 300,
        deep: true,
        max_pages_per_section: input.max_per_section.unwrap_or(0),
    };
    let start_id = {
        let idx = state.index.read().await;
        idx.docs().iter().map(|d| d.id + 1).max().unwrap_or(0)
    };
    if !crate::fetch::is_allowed_public_url(&parsed) {
        return Err((StatusCode::BAD_REQUEST, "only public http/https URLs are allowed".into()));
    }
    let client = crate::fetch::secure_client_builder()
        .timeout(Duration::from_secs(12))
        .connect_timeout(Duration::from_secs(4))
        .user_agent("Mozilla/5.0 (compatible; BegardBot/2.0; +https://begard.example/crawler-policy)")
        .redirect(crate::fetch::safe_redirect_policy(5))
        .build()
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let got = crawler::crawl_site_deep(&client, &input.url, start_id, &cfg, |_| {})
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, e))?;
    let fetched = got.len();
    let mut titles = Vec::new();
    let _persist = state.persist_lock.lock().await;
    let mut docs: Vec<Doc> = {
        let idx = state.index.read().await;
        idx.docs().to_vec()
    };
    let mut next_id = docs.iter().map(|d| d.id + 1).max().unwrap_or(0);
    for mut d in got {
        titles.push(serde_json::json!({"title": d.title, "url": d.url}));
        let canon = crawler::canonicalize_url(&d.url).unwrap_or_else(|| d.url.clone());
        let pos = docs.iter().position(|x| {
            x.url == d.url
                || crawler::canonicalize_url(&x.url).unwrap_or_else(|| x.url.clone()) == canon
        });
        if let Some(p) = pos {
            d.id = docs[p].id;
            docs[p] = d;
        } else {
            d.id = next_id;
            next_id += 1;
            docs.push(d);
        }
    }
    if fetched > 0 {
        let data_dir = state.data_dir.clone();
        let new_index = tokio::task::spawn_blocking(move || {
            save_docs(&data_dir, &docs)?;
            Ok::<Index, String>(Index::from_docs(docs))
        })
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        replace_index(&state, new_index).await;
    }
    if let Ok(mut seen) = state.last_seen.lock() {
        *seen = file_stamp(&state.data_dir);
    }
    Ok(Json(serde_json::json!({
        "url": input.url,
        "fetched": fetched,
        "pages": titles,
        "docs_total": fetched,
    })))
}

/// List indexed pages of a site (domain + subdomains) with section coverage.
async fn api_site_pages(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let raw = p
        .get("domain")
        .or_else(|| p.get("site"))
        .cloned()
        .unwrap_or_default();
    let dom = raw.trim().trim_start_matches("www.").to_lowercase();
    if dom.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "missing ?domain=".into()));
    }
    let idx = state.index.read().await;
    let mut pages = Vec::new();
    let mut sections: HashMap<String, usize> = HashMap::new();
    let mut langs: HashMap<String, usize> = HashMap::new();
    let mut latest: Option<String> = None;
    for d in idx.docs() {
        let host = d.domain.trim_start_matches("www.").to_lowercase();
        if !(host == dom || host.ends_with(&format!(".{dom}"))) {
            continue;
        }
        if let Ok(u) = reqwest::Url::parse(&d.url) {
            let s = u
                .path_segments()
                .and_then(|mut x| x.next().map(|x| x.to_string()))
                .unwrap_or_default();
            if !s.is_empty() {
                *sections.entry(s).or_insert(0) += 1;
            }
        }
        *langs.entry(d.lang.clone()).or_insert(0) += 1;
        if !d.published_at.is_empty()
            && latest.as_ref().map_or(true, |l| &d.published_at > l)
        {
            latest = Some(d.published_at.clone());
        }
        pages.push(serde_json::json!({
            "id": d.id,
            "url": d.url,
            "title": d.title,
            "lang": d.lang,
            "published_at": d.published_at,
            "outlinks": d.outlinks.len(),
        }));
    }
    let mut section_list: Vec<(String, usize)> = sections.into_iter().collect();
    section_list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(Json(serde_json::json!({
        "domain": dom,
        "pages": pages.len(),
        "sections": section_list.into_iter().map(|(s, c)| serde_json::json!({"section": s, "pages": c})).collect::<Vec<_>>(),
        "langs": langs,
        "latest_published_at": latest,
        "items": pages,
    })))
}

/// Frontier inspection endpoint: queue counts + top pending rows.
async fn api_frontier(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Json<serde_json::Value> {
    let status = p.get("status").map(|s| s.as_str()).filter(|s| !s.is_empty());
    let limit = p
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(50)
        .min(500);
    let (counts, items, seen_count) = {
        let Ok(store) = state.store.lock() else {
            return Json(serde_json::json!({"error": "store unavailable"}));
        };
        let counts = store.queue_counts();
        let items = store
            .queue_list(status, limit)
            .into_iter()
            .map(|i| serde_json::json!({
                "url": i.url, "domain": i.domain, "depth": i.depth,
                "priority": i.priority, "source": i.source,
            }))
            .collect::<Vec<_>>();
        (counts, items, store.seen_count())
    };
    Json(serde_json::json!({
        "pending": counts.pending, "crawled": counts.crawled,
        "failed": counts.failed, "in_progress": counts.in_progress,
        "seen_urls": seen_count, "items": items,
    }))
}

/// Retry failed frontier rows (attempts preserved, priority lowered 10%).
async fn api_frontier_retry(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let n = state
        .store
        .lock()
        .map(|s| s.queue_retry_failed())
        .unwrap_or(0);
    Json(serde_json::json!({"requeued": n}))
}

/// Debug endpoint: explain how the frontier policy scores/classifies a URL.
async fn api_link_score(Query(p): Query<HashMap<String, String>>) -> Json<serde_json::Value> {
    let raw = p.get("url").cloned().unwrap_or_default();
    let anchor = p.get("anchor").cloned().unwrap_or_default();
    let rel = p.get("rel").cloned().unwrap_or_default();
    let host = p
        .get("host")
        .cloned()
        .or_else(|| {
            reqwest::Url::parse(&raw)
                .ok()
                .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_lowercase()))
        })
        .unwrap_or_default();
    let parsed = reqwest::Url::parse(&raw).ok();
    let canonical = crawler::canonicalize_url(&raw);
    let score = crawl_policy::score_link(&raw, &host, &anchor, &rel, false);
    let trap = parsed.as_ref().and_then(|u| {
        crawl_policy::query_trap_reason(u).or_else(|| crawl_policy::path_trap_reason(u))
    });
    Json(serde_json::json!({
        "url": raw,
        "canonical": canonical,
        "allowed": score.is_some(),
        "score": score,
        "trap_reason": trap,
        "utility_path": parsed.as_ref().and_then(crawl_policy::is_utility_path),
        "asset_extension": parsed.as_ref().map(crawl_policy::is_asset_extension),
        "article_like": parsed.as_ref().map(crawl_policy::is_article_like),
        "section_hub": parsed.as_ref().map(crawl_policy::is_section_hub),
        "path_depth": parsed.as_ref().map(crawl_policy::path_depth),
        "anchor_value": crawl_policy::anchor_value(&anchor),
    }))
}

/// Normalize a robots URL/domain input to a public http(s) origin, preserving
/// non-default ports and rejecting non-http schemes such as `file://`.
fn robots_origin(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("missing url".into());
    }
    let candidate = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{raw}/")
    };
    let parsed = reqwest::Url::parse(&candidate).map_err(|e| format!("invalid url: {e}"))?;
    if !crate::fetch::is_allowed_public_url(&parsed) {
        return Err("only public http/https URLs are allowed".into());
    }
    let host = parsed.host_str().unwrap_or("");
    let bare = host.trim_end_matches('.').trim_matches(['[', ']']);
    let is_ip = bare.parse::<std::net::IpAddr>().is_ok();
    if !is_ip && (bare.starts_with('.') || !bare.contains('.')) {
        return Err("invalid url: host must be a public domain".into());
    }
    Ok(parsed.origin().ascii_serialization())
}

/// Inspect a site's robots.txt using the same parser as the crawler.
async fn api_robots(
    Query(p): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let raw = p
        .get("url")
        .or_else(|| p.get("domain"))
        .cloned()
        .unwrap_or_default();
    let origin = robots_origin(&raw).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let client = crawler::http_client();
    let resp = client
        .get(format!("{origin}/robots.txt"))
        .send()
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let rules = crawl_policy::parse_robots(&text, "begardbot");
    let test_path = p.get("path").cloned().unwrap_or_else(|| "/".to_string());
    let allowed = crawl_policy::robots_allows_policy(&rules, &test_path);
    Ok(Json(serde_json::json!({
        "origin": origin,
        "status": status,
        "bytes": text.len(),
        "rules": rules.rules.len(),
        "crawl_delay_ms": rules.crawl_delay_ms,
        "request_rate": rules.request_rate,
        "sitemaps": rules.sitemaps,
        "test_path": test_path,
        "allowed": allowed,
        "disallow_preview": rules.rules.iter().filter(|(a, _)| !*a).take(20).map(|(_, p)| p).collect::<Vec<_>>(),
    })))
}

/// Self-hosted sitemap of indexed URLs (cap 5000, homepage links first).
async fn self_sitemap(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let idx = state.index.read().await;
    let mut urls: Vec<String> = idx.docs().iter().map(|d| d.url.clone()).collect();
    urls.sort();
    urls.dedup();
    urls.truncate(5000);
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n");
    for u in urls {
        xml.push_str("<url><loc>");
        xml.push_str(&html_escape(&u));
        xml.push_str("</loc></url>\n");
    }
    xml.push_str("</urlset>\n");
    (
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        xml,
    )
}

/// Public crawler policy page (robots.txt for Begard's own host + engine UX).
async fn self_robots() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        "User-agent: *\nAllow: /\nDisallow: /api/\n\n# Begard crawler policy: https://begard.example/crawler-policy\n# Crawl-delay: 1\n",
    )
}

/// Sorter AI agent status + config (no secrets) + lexicon/topic totals.
async fn api_sorter(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let info = state.sorter.config.public_info();
    let (lex_stats, lex_entries, learned_edges) = {
        let idx = state.index.read().await;
        (
            idx.lexicon().stats(),
            idx.lexicon().len(),
            idx.learned_edge_count(),
        )
    };
    let topics_sites = state.topics.read().await.sites.len();
    let status = state
        .sorter_status
        .lock()
        .map(|s| {
            let mut st = s.clone();
            st.lexicon_entries = lex_entries;
            st.topics_sites = topics_sites;
            st
        })
        .unwrap_or_default();
    Json(serde_json::json!({
        "status": status,
        "config": info,
        "lexicon": lex_stats,
        "lexicon_entries": lex_entries,
        "learned_edges": learned_edges,
        "topics_sites": topics_sites,
    }))
}

/// Trigger one sorter/auto-lexicon cycle now.
/// Query: `batch=8`, `sites=2`, optional `words=word1,word2` (or `word=`).
async fn api_sorter_run(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Json<SorterTickReport> {
    let batch = p
        .get("batch")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(state.sorter.config.batch_size)
        .clamp(1, 32);
    let sites = p
        .get("sites")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(2)
        .clamp(0, 8);
    let explicit = p
        .get("words")
        .or_else(|| p.get("word"))
        .map(|raw| {
            raw.split(',')
                .map(|w| w.trim().to_string())
                .filter(|w| !w.is_empty())
                .take(32)
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty());
    Json(sorter_tick(&state, batch, explicit, sites).await)
}

/// Legacy finder-helper status: config (no secrets), telemetry, discovered
/// models, benchmark history and persisted role suggestions.
async fn api_finder_helper(State(state): State<Arc<AppState>>) -> Json<Value> {
    let status = state
        .finder_helper_status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    let (models, benchmarks, suggestions) = match state.store.lock() {
        Ok(store) => (
            store.finder_models(64),
            store.finder_benchmarks(32),
            store.finder_suggestions(),
        ),
        Err(_) => (Vec::new(), Vec::new(), Vec::new()),
    };
    Json(json!({
        "status": status,
        "config": state.finder_helper.config.public_info(),
        "models": models,
        "benchmarks": benchmarks,
        "suggestions": suggestions,
    }))
}

/// Trigger one finder-helper discovery + benchmark + suggestion cycle now.
async fn api_finder_helper_run(
    State(state): State<Arc<AppState>>,
) -> Json<FinderHelperTickReport> {
    Json(finder_helper_tick(&state).await)
}

/// Bilingual lexicon inspection / word-meaning / semantic-network lookup.
/// `GET /api/v1/lexicon` -> stats + recent auto-grown entries.
/// `GET /api/v1/lexicon?term=دانشگاه` -> entry, expansions, related terms,
/// learned co-occurrence neighbours and site-topic usage.
async fn api_lexicon(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Json<serde_json::Value> {
    let raw = p.get("term").or_else(|| p.get("word")).cloned().unwrap_or_default();
    let limit = p
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(20)
        .min(200);
    let (lex, learned_related) = {
        let idx = state.index.read().await;
        let term = crate::lexicon::canonical_key(&raw);
        let learned = if term.is_empty() {
            Vec::new()
        } else {
            idx.learned_related(&term)
        };
        (idx.lexicon().clone(), learned)
    };
    let stats = lex.stats();
    if raw.trim().is_empty() {
        let mut auto_entries: Vec<(String, crate::lexicon::LexEntry)> = lex
            .entries
            .iter()
            .filter(|(_, e)| e.source != "seed")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        auto_entries.sort_by(|a, b| a.0.cmp(&b.0));
        auto_entries.truncate(limit);
        return Json(serde_json::json!({
            "stats": stats,
            "auto_entries": auto_entries.into_iter().map(|(k, v)| serde_json::json!({
                "term": k, "entry": v, "expansions": lex.expansions(&k), "related": lex.related(&k)
            })).collect::<Vec<_>>(),
        }));
    }
    let key = crate::lexicon::canonical_key(&raw);
    let entry = lex.get(&raw);
    Json(serde_json::json!({
        "stats": stats,
        "term": key,
        "found": entry.is_some(),
        "entry": entry,
        "expansions": lex.expansions(&raw),
        "related": lex.related(&raw),
        "learned_related": learned_related.into_iter().map(|(t, w)| serde_json::json!({"term": t, "weight": w})).collect::<Vec<_>>(),
    }))
}

/// Grow the lexicon explicitly: `POST /api/v1/lexicon/grow?word=کوانتوم`
/// (or `words=a,b`). Uses the sorter agent if enabled and/or translation
/// providers, persists `lexicon.json`, then swaps it into the live index.
async fn api_lexicon_grow(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Json<serde_json::Value> {
    let words: Vec<String> = p
        .get("words")
        .or_else(|| p.get("word"))
        .map(|raw| {
            raw.split(',')
                .map(|w| w.trim().to_string())
                .filter(|w| !w.is_empty())
                .take(32)
                .collect()
        })
        .unwrap_or_default();
    if words.is_empty() {
        return Json(serde_json::json!({"error": "missing ?word= or ?words="}));
    }
    let report = sorter_tick(&state, words.len(), Some(words.clone()), 0).await;
    let entries = {
        let idx = state.index.read().await;
        words
            .iter()
            .map(|w| {
                serde_json::json!({
                    "term": crate::lexicon::canonical_key(w),
                    "entry": idx.lexicon().get(w),
                    "expansions": idx.lexicon().expansions(w),
                    "related": idx.lexicon().related(w),
                })
            })
            .collect::<Vec<_>>()
    };
    Json(serde_json::json!({
        "report": report,
        "entries": entries,
    }))
}

/// Automatic site-topic profiles. `?domain=digiato.com` returns one profile;
/// otherwise returns the largest sites (optionally `?limit=50`).
async fn api_topics(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Json<serde_json::Value> {
    let store = state.topics.read().await.clone();
    if let Some(dom) = p.get("domain").or_else(|| p.get("site")) {
        let key = dom.trim().trim_start_matches("www.").to_lowercase();
        return match store.for_domain(&key) {
            Some(profile) => Json(serde_json::json!({
                "generated_at": store.generated_at,
                "sites_total": store.sites.len(),
                "profile": profile,
            })),
            None => Json(serde_json::json!({
                "generated_at": store.generated_at,
                "sites_total": store.sites.len(),
                "profile": null,
                "found": false,
            })),
        };
    }
    let limit = p
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(50)
        .min(500);
    let mut profiles: Vec<&SiteTopicProfile> = store.sites.values().collect();
    profiles.sort_by(|a, b| b.pages.cmp(&a.pages).then_with(|| a.domain.cmp(&b.domain)));
    profiles.truncate(limit);
    Json(serde_json::json!({
        "generated_at": store.generated_at,
        "sites_total": store.sites.len(),
        "profiles": profiles,
    }))
}

/// Query intelligence endpoint: intent, topic, language, transliteration,
/// acronyms and lexicon refinements for a raw query.
async fn api_query_intel(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Json<serde_json::Value> {
    let q = p.get("q").cloned().unwrap_or_default();
    let idx = state.index.read().await;
    let intel = idx.analyze_query(&q);
    let refinements = crate::query_intel::topic_refinements(&intel, idx.lexicon(), 8);
    Json(serde_json::json!({
        "query": q,
        "intel": intel,
        "refinements": refinements,
    }))
}

/// Transliterate a Persian phrase to Latin (pinglish helper).
async fn api_transliterate(
    Query(p): Query<HashMap<String, String>>,
) -> Json<serde_json::Value> {
    let q = p.get("q").cloned().unwrap_or_default();
    Json(serde_json::json!({
        "query": q,
        "transliteration": crate::query_intel::transliterate_fa(&q),
    }))
}


// ---------------------------------------------------------------------------
// Accounts, cookies, guest identity
// ---------------------------------------------------------------------------

const SESSION_COOKIE: &str = "begard_session";
const GUEST_COOKIE: &str = "begard_guest";
const SESSION_TTL_SECS: i64 = 30 * 24 * 3600;

fn parse_cookies(headers: &HeaderMap) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(raw) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) else {
        return out;
    };
    for part in raw.split(';') {
        let Some((k, v)) = part.trim().split_once('=') else {
            continue;
        };
        let k = k.trim();
        if !k.is_empty() {
            out.insert(k.to_string(), v.trim().to_string());
        }
    }
    out
}

fn cookie_header(name: &str, value: &str, max_age: i64, http_only: bool, secure: bool) -> String {
    format!(
        "{name}={value}; Path=/; Max-Age={max_age}; SameSite=Lax{}{}",
        if http_only { "; HttpOnly" } else { "" },
        if secure { "; Secure" } else { "" }
    )
}

/// Mark cookies `Secure` when served over HTTPS (directly or via a TLS
/// reverse proxy) or when `BEGARD_COOKIE_SECURE=1` forces it. Plain local
/// HTTP development stays usable.
fn cookies_secure(headers: &HeaderMap) -> bool {
    if config::env_bool_opt("BEGARD_COOKIE_SECURE") == Some(true) {
        return true;
    }
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(|v| v.trim().eq_ignore_ascii_case("https"))
        .unwrap_or(false);
    if proto {
        return true;
    }
    headers
        .get("forwarded")
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            v.split(';').any(|part| {
                part.trim()
                    .split_once('=')
                    .map(|(k, val)| {
                        k.trim().eq_ignore_ascii_case("proto")
                            && val.trim().trim_matches('"').eq_ignore_ascii_case("https")
                    })
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

fn current_user(state: &AppState, headers: &HeaderMap) -> Option<User> {
    let cookies = parse_cookies(headers);
    let tok = cookies.get(SESSION_COOKIE)?;
    if !accounts::valid_token(tok) {
        return None;
    }
    state.store.lock().ok()?.user_by_session(tok)
}

/// Stable storage key for the current identity: `u{id}` for logged-in users,
/// `g{token}` for guests with a guest cookie, or `g0` as a fallback.
fn identity_key(state: &AppState, headers: &HeaderMap) -> (String, Option<User>) {
    if let Some(u) = current_user(state, headers) {
        return (format!("u{}", u.id), Some(u));
    }
    let cookies = parse_cookies(headers);
    if let Some(g) = cookies.get(GUEST_COOKIE) {
        if accounts::valid_token(g) {
            return (format!("g{g}"), None);
        }
    }
    ("g0".to_string(), None)
}

/// Issues a stable per-browser guest identity cookie when the request has
/// neither a valid user session nor a guest identity yet. The cookie is added
/// to the request headers too, so handlers in the same request observe it.
async fn guest_identity_mw(
    State(state): State<Arc<AppState>>,
    mut req: Request,
    next: Next,
) -> Response {
    let cookies = parse_cookies(req.headers());
    let session_ok = cookies
        .get(SESSION_COOKIE)
        .map(|t| {
            accounts::valid_token(t)
                && state
                    .store
                    .lock()
                    .ok()
                    .and_then(|st| st.user_by_session(t))
                    .is_some()
        })
        .unwrap_or(false);
    let guest_ok = cookies
        .get(GUEST_COOKIE)
        .map(|t| accounts::valid_token(t))
        .unwrap_or(false);
    let mut new_guest = None;
    if !session_ok && !guest_ok {
        let tok = accounts::new_token("g_", 24);
        let pair = format!("{GUEST_COOKIE}={tok}");
        let combined = match req.headers().get(header::COOKIE).and_then(|v| v.to_str().ok()) {
            Some(existing) if !existing.is_empty() => format!("{existing}; {pair}"),
            _ => pair,
        };
        if let Ok(hv) = HeaderValue::from_str(&combined) {
            req.headers_mut().insert(header::COOKIE, hv);
        }
        new_guest = Some(cookie_header(
            GUEST_COOKIE,
            &tok,
            365 * 86400,
            true,
            cookies_secure(req.headers()),
        ));
    }
    let mut res = next.run(req).await;
    if let Some(c) = new_guest {
        if let Ok(hv) = HeaderValue::from_str(&c) {
            res.headers_mut().append(header::SET_COOKIE, hv);
        }
    }
    res
}

fn with_cookie(mut res: Response, cookie: Option<String>) -> Response {
    if let Some(c) = cookie {
        if let Ok(hv) = HeaderValue::from_str(&c) {
            res.headers_mut().insert(header::SET_COOKIE, hv);
        }
    }
    res
}

fn json_auth_ok(value: Value, cookie: Option<String>) -> Response {
    with_cookie(Json(value).into_response(), cookie)
}

fn json_error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": message }))).into_response()
}

fn user_widget(user: Option<&User>) -> String {
    match user {
        Some(u) => {
            let initial: String = u
                .display_name
                .chars()
                .next()
                .or_else(|| u.username.chars().next())
                .unwrap_or('?')
                .to_string();
            format!(
                "<a class=\"avatar\" href=\"/account\" title=\"{} ({})\" aria-label=\"حساب کاربری\"><span style=\"background:{}\">{}</span></a>",
                html_escape(&u.display_name),
                html_escape(&u.username),
                accounts::avatar_color(&u.username),
                html_escape(&initial.to_uppercase())
            )
        }
        None => {
            "<a class=\"signin\" href=\"/login\">ورود</a><a class=\"signup\" href=\"/signup\">ثبت‌نام</a>".to_string()
        }
    }
}

async fn api_auth_signup(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Response {
    let username = accounts::normalize_username(v.get("username").and_then(|x| x.as_str()).unwrap_or(""));
    if let Err(e) = accounts::validate_username(&username) {
        return json_error(StatusCode::BAD_REQUEST, &e);
    }
    let password = v.get("password").and_then(|x| x.as_str()).unwrap_or("");
    if let Err(e) = accounts::validate_password(password) {
        return json_error(StatusCode::BAD_REQUEST, &e);
    }
    let email = v.get("email").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    if let Err(e) = accounts::validate_email(&email) {
        return json_error(StatusCode::BAD_REQUEST, &e);
    }
    let display_raw = v.get("display_name").and_then(|x| x.as_str()).unwrap_or("").trim();
    let display_name = if display_raw.is_empty() { username.clone() } else { display_raw.chars().take(60).collect::<String>() };
    let salt = accounts::new_salt();
    let hash = accounts::hash_password(&salt, password);
    let token = accounts::new_token("s_", 24);
    let result = {
        let store = state.store.lock().unwrap();
        let created = store.create_user(&username, &display_name, &email, &salt, &hash);
        match created {
            Ok(user) => {
                store.create_session(&token, user.id, SESSION_TTL_SECS);
                Ok(user)
            }
            Err(e) => Err(e),
        }
    };
    match result {
        Ok(user) => json_auth_ok(
            json!({ "ok": true, "user": user }),
            Some(cookie_header(
                SESSION_COOKIE,
                &token,
                SESSION_TTL_SECS,
                true,
                cookies_secure(&headers),
            )),
        ),
        Err(e) => json_error(StatusCode::CONFLICT, &e),
    }
}

async fn api_auth_login(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Response {
    let username = accounts::normalize_username(v.get("username").and_then(|x| x.as_str()).unwrap_or(""));
    let password = v.get("password").and_then(|x| x.as_str()).unwrap_or("");
    if username.is_empty() || password.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "نام کاربری و گذرواژه لازم است.");
    }
    let auth = { state.store.lock().unwrap().find_user_auth(&username) };
    let Some(auth) = auth else {
        return json_error(StatusCode::UNAUTHORIZED, "نام کاربری یا گذرواژه نادرست است.");
    };
    if !accounts::verify_password(&auth.salt, password, &auth.pass_hash) {
        return json_error(StatusCode::UNAUTHORIZED, "نام کاربری یا گذرواژه نادرست است.");
    }
    let token = accounts::new_token("s_", 24);
    {
        let store = state.store.lock().unwrap();
        store.create_session(&token, auth.user.id, SESSION_TTL_SECS);
    }
    json_auth_ok(
        json!({ "ok": true, "user": auth.user }),
        Some(cookie_header(
            SESSION_COOKIE,
            &token,
            SESSION_TTL_SECS,
            true,
            cookies_secure(&headers),
        )),
    )
}

async fn api_auth_logout(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if let Some(tok) = parse_cookies(&headers).get(SESSION_COOKIE) {
        let _ = state.store.lock().map(|st| st.delete_session(tok));
    }
    json_auth_ok(
        json!({ "ok": true }),
        Some(cookie_header(
            SESSION_COOKIE,
            "",
            0,
            true,
            cookies_secure(&headers),
        )),
    )
}

async fn api_auth_me(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Json<Value> {
    let (key, user) = identity_key(&state, &headers);
    let store = state.store.lock().unwrap();
    let stats = store.user_stats(&key);
    let recent = store.recent_user_searches(&key, 8);
    Json(json!({
        "authenticated": user.is_some(),
        "user": user,
        "key": key,
        "stats": stats,
        "recent_searches": recent,
    }))
}

async fn api_auth_profile(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Response {
    let Some(user) = current_user(&state, &headers) else {
        return json_error(StatusCode::UNAUTHORIZED, "برای ویرایش حساب وارد شوید.");
    };
    let display = v
        .get("display_name")
        .and_then(|x| x.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(60).collect::<String>())
        .unwrap_or_else(|| user.display_name.clone());
    let email = v.get("email").and_then(|x| x.as_str()).unwrap_or(&user.email).trim().to_string();
    if let Err(e) = accounts::validate_email(&email) {
        return json_error(StatusCode::BAD_REQUEST, &e);
    }
    let updated = {
        let store = state.store.lock().unwrap();
        if let Err(e) = store.update_user(user.id, &display, &email) {
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, &e);
        }
        store.user_by_id(user.id)
    };
    json_auth_ok(json!({ "ok": true, "user": updated }), None)
}

// ---------------------------------------------------------------------------
// AI agent: retrieval, streaming SSE, overview JSON, threads, notebooks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct AiRetrieval {
    sources: Vec<AiSource>,
    topic: String,
    lang: String,
    intent: String,
    confidence: f64,
    sufficient: bool,
    queries: usize,
    rounds: usize,
}

/// Pick an actual answer window from the indexed page (body/meta): a
/// complete sentence when possible, or a tight window around the query
/// terms for nav-heavy pages. Strips prices/counts and site chrome so the
/// AI agent gets readable factual material rather than a SERP teaser.
fn ai_excerpt(idx: &Index, pos: usize, terms: &[String], q: &str) -> String {
    let doc = &idx.docs()[pos];
    // Strip MediaWiki interlanguage/site notice and keep the article text
    // that follows it.
    let strip_wiki = |t: &str| -> String {
        for marker in ["از ویکی‌پدیا، دانشنامهٔ آزاد", "از ویکی‌نبشته", "از ویکی‌واژه"] {
            if let Some(pos) = t.find(marker) {
                return t[pos + marker.len()..].trim_start().to_string();
            }
        }
        t.to_string()
    };
    let meta_src = strip_wiki(&doc.meta_desc);
    let body_src = strip_wiki(&doc.body);
    let q_low = q.to_lowercase();
    let ask_what = q_low.contains("چیست") || q_low.contains("چیه") || q_low.contains("what");
    let ask_how = q_low.contains("چطور") || q_low.contains("چگونه") || q_low.contains("how") || q_low.contains("چرا");
    let junk = [
        "کوکی", "cookie", "حریم خصوصی", "privacy policy", "تمام حقوق", "all rights reserved",
        "ثبت‌نام", "ثبت نام", "عضویت", "ورود", "sign in", "log in", "خبرنامه", "newsletter",
        "تبلیغات", "advertis", "کلیک کنید", "بیشتر بخوانید", "read more", "app store",
        "google play", "javascript", "مرورگر خود", "subscribe", "اشتراک", "ارسال نظر",
        "دیدگاه", "کپی لینک", "share this", "دسته‌بندی", "دسته بندی", "صفحه اصلی",
        "تماس با ما", "درباره ما", "منوی اصلی", "جستجو", "تومان", "ریال", "افزودن به سبد",
        "سبد خرید", "گواهی‌نامه", "امتیاز کاربران", "محبوب کاربران", "شعب ما", "دقیقه قبل",
        "ساعت قبل", "روز پیش", "هفته پیش", "بازدید", "کلمات کلیدی", "برچسب", "نویسنده",
        "فرصت های شغلی", "فرصت‌های شغلی", "جدول امتیازات", "مینی‌کمپ", "کسب‌وکارها", "مسابقه",
        "آهنگ", "موزیک", "متن آهنگ", "منتورینگ", "بازار کار", "پروژه‌های تیمی",
        "همراه با اجرای", "آخرین اخبار", "تاپ دسامبر", "تمامی ادارات", "آیین‌های",
        "محصولات", "خدمات", "راهکارهای", "شرکتی فعال", "تماس خودکار", "پرسش‌های متداول",
        "پرش به محتوا", "ابهام‌زدایی", "ابهام زدایی", "دانشنامهٔ آزاد", "برای دیگر کاربردها",
        "بخش‌های صفحه", "صفحهٔ اصلی",
    ];
    let cleanup = |raw: &str| -> String {
        let mut kept: Vec<&str> = Vec::new();
        for w in raw.split_whitespace() {
            // Keep standalone punctuation so definitions stay readable, and
            // keep 4+ digit numbers (years, versions) while dropping prices
            // and counts.
            if matches!(w, "(" | ")" | ":" | "،" | "؛" | "." | "?" | "؟" | "«" | "»") {
                kept.push(w);
                continue;
            }
            if w.chars().all(|c| matches!(c, '(' | ')' | '[' | ']' | ':' | ',' | '،' | '؛' | '.' | '?' | '؟')) {
                // Drop citation markers like "[" "]" but keep meaningful
                // parentheses tokens when they stand alone with content.
                if w.chars().all(|c| matches!(c, '[' | ']')) {
                    continue;
                }
            }
            let t = w.trim_matches(|c: char| " -–—:؛,،…•|()[]«»".contains(c));
            if t.is_empty() {
                continue;
            }
            let digitish = t.chars().filter(|c| c.is_ascii_digit() || ('۰'..='۹').contains(c)).count();
            let total = t.chars().count().max(1);
            if (digitish * 3 >= total && digitish < 4)
                || t.contains('٪')
                || t.contains('%')
                || t.contains("تومان")
                || t.contains("ریال")
            {
                continue;
            }
            kept.push(w);
        }
        kept.join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim_matches(|c: char| " -–—:؛,،…•|".contains(c))
            .to_string()
    };
    let mut cands: Vec<(f64, String)> = Vec::new();
    let mut consider = |raw: &str, boost: f64, cands: &mut Vec<(f64, String)>| {
        let lower = raw.to_lowercase();
        if junk.iter().any(|j| lower.contains(j)) {
            return;
        }
        let clean = cleanup(raw);
        let len = clean.chars().count();
        if !(24..=380).contains(&len) {
            return;
        }
        let low = clean.to_lowercase();
        if ask_what
            && (low.starts_with("اینکه ")
                || low.starts_with("این که ")
                || (low.contains("چیست") && !low.contains(" است")))
        {
            return;
        }
        if low.contains("ن ب و") || low.starts_with("lg ") {
            return;
        }
        let mut matched: Vec<&str> = Vec::new();
        let mut first_pos: Option<usize> = None;
        let mut last_end = 0usize;
        for t in terms {
            let tl = t.to_lowercase();
            if tl.chars().count() < 2 {
                continue;
            }
            if let Some(b) = low.find(&tl) {
                matched.push(t.as_str());
                let cp = low[..b].chars().count();
                first_pos = Some(first_pos.map_or(cp, |x: usize| x.min(cp)));
                last_end = last_end.max(cp + tl.chars().count());
            }
        }
        if matched.is_empty() && boost < 0.5 {
            return;
        }
        let proximity = match first_pos {
            Some(f) => (last_end - f).min(120) as f64,
            None => 80.0,
        };
        let has_verb = [" است", " هست", " می‌", " می ", " شد", " کرد", " دارد", " شامل",
            " باعث", " برای", " is ", " are ", " can ", " helps ", " allows ", " used ",
            " عبارت", " شاخه", " نوعی", " یعنی", " تعریف", " نام دارد"]
            .iter()
            .any(|v| low.contains(v));
        let cue = if ask_what {
            [" است", " هست", " عبارت", " شاخه", " نوعی", " یعنی", " تعریف", " به ", " گفته", " is ", " refers", " means"]
                .iter().any(|v| low.contains(v))
        } else if ask_how {
            [" برای", " می‌توان", " می‌توانید", " ابتدا", " سپس", " مراحل", " روش", " استفاده", " how ", " can "]
                .iter().any(|v| low.contains(v))
        } else {
            has_verb
        };
        // Real factual sentences carry a verb (or a definitional cue);
        // headings and nav blocks do not.
        if !has_verb && !cue {
            return;
        }
        let starts_subject = terms
            .iter()
            .any(|t| low.trim_start().starts_with(&t.to_lowercase()));
        let strong_def = ["عبارت است", "عبارتند از", "شاخه‌ای از", "شاخه ای از", "نوعی",
            "گفته می‌شود", "گفته می شود", "تعریف", "شناخته می‌شود", "به انگلیسی",
            "نامیده می‌شود", "مطالعه این که", "دانشی در رایانه", "شاخه‌ای از علوم"]
            .iter()
            .any(|v| low.contains(v))
            || (low.contains(" یک ") && (low.contains(" است") || low.contains(" هست")));
        let repeated_subject = terms.iter().any(|t| {
            let tl = t.to_lowercase();
            if tl.chars().count() < 3 {
                return false;
            }
            match (low.find(&tl), low.rfind(&tl)) {
                (Some(a), Some(b)) if b > a && b - a < 70 => true,
                _ => false,
            }
        });
        let marketing = ["خرید", "تخفیف", "فروش", "محصول", "راهکار", "خدمات", "شرکت",
            "آگهی", "دانلود", "اپلیکیشن", "شگفت", "قابلیت", "ویژگی", "تومان"]
            .iter()
            .filter(|m| low.contains(*m))
            .count();
        let list_heavy = clean.matches('،').count() >= 6
            || clean.matches(',').count() >= 6
            || clean.matches('|').count() >= 1;
        let mut score = matched.len() as f64 * 2.8
            + if matched.len() >= 2 { 1.7 - proximity / 100.0 } else { 0.0 }
            + if starts_subject { 1.4 } else { 0.0 }
            + if has_verb { 0.9 } else { 0.0 }
            + if cue { 1.4 } else { 0.0 }
            + if strong_def { 3.2 } else { 0.0 }
            + boost
            + (len.min(150) as f64) / 360.0
            - if repeated_subject { 2.2 } else { 0.0 }
            - if list_heavy { 1.8 } else { 0.0 }
            - marketing as f64 * 0.9;
        if !has_verb {
            score -= 0.8;
        }
        if score < 1.5 {
            return;
        }
        cands.push((score, clean));
    };
    let mut add_text = |text: &str, boost: f64, cands: &mut Vec<(f64, String)>| {
        let mut cur = String::new();
        let mut flush = |raw: &str, cands: &mut Vec<(f64, String)>| {
            let s = raw.trim();
            if s.is_empty() {
                return;
            }
            let lower = s.to_lowercase();
            // A short, clean sentence is used whole. For very long chunks
            // (or punctuation-free navigation blocks) take a window around
            // the best query-term occurrence.
            if s.chars().count() <= 260 {
                consider(s, boost, cands);
                return;
            }
            // Long punctuation-free chunks are usually navboxes/infoboxes
            // glued to the article lead (MediaWiki). Try a bounded window
            // starting at every occurrence of a query term and let `consider`
            // score them — the definition occurrence wins on cues, while
            // nav-list occurrences fail the verb/definition check.
            let chars: Vec<char> = s.chars().collect();
            let mut made = 0usize;
            for t in terms {
                let tl = t.to_lowercase();
                if tl.chars().count() < 2 {
                    continue;
                }
                for (b, _) in lower.match_indices(&tl).take(30) {
                    let cpos = lower[..b].chars().count();
                    // Only start at a real word boundary (not mid-word).
                    if cpos > 0 && chars[cpos - 1].is_alphanumeric() {
                        continue;
                    }
                    let end = (cpos + 280).min(chars.len());
                    let mut e = end;
                    while e > cpos + 40 && e < chars.len() && chars[e].is_alphanumeric() {
                        e -= 1;
                    }
                    let win: String = chars[cpos..e].iter().collect();
                    consider(&win, boost, cands);
                    made += 1;
                    if made >= 40 {
                        break;
                    }
                }
                if made >= 40 {
                    break;
                }
            }
            if made == 0 {
                let win: String = chars[..260.min(chars.len())].iter().collect();
                consider(&win, boost, cands);
            }
        };
        for ch in text.chars() {
            if matches!(ch, '.' | '!' | '?' | '؟' | '؛' | '…' | '\n' | '۔') {
                flush(&cur, cands);
                cur.clear();
            } else {
                cur.push(ch);
            }
        }
        flush(&cur, cands);
    };
    if !meta_src.trim().is_empty() {
        add_text(&meta_src, 0.8, &mut cands);
    }
    if !body_src.trim().is_empty() {
        add_text(&body_src, 0.0, &mut cands);
    }
    cands.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    cands.into_iter().next().map(|(_, s)| s).unwrap_or_default()
}

/// Fallback single-query retrieval used only if the search-agent planner finds
/// no usable passages (very thin corpus or opaque navigational query).
fn retrieve_for_ai_legacy(
    idx: &Index,
    q: &str,
    max_sources: usize,
    safe_search: bool,
) -> AiRetrieval {
    let intel = idx.analyze_query(q);
    let terms = scoring_terms(&parse_query(q));
    let fetch = (max_sources * 3).max(12);
    let hits = idx.search_safe(q, fetch, safe_search);
    let mut per_domain: HashMap<String, usize> = HashMap::new();
    let mut sources: Vec<AiSource> = Vec::new();
    // Prefer specific article pages over site homepages as AI sources; fall
    // back to homepages when the query is navigational or the corpus is thin.
    for pass in 0..2 {
        for &(pos, _score) in &hits {
            if sources.len() >= max_sources {
                break;
            }
            if pass == 1 && sources.len() >= 2 {
                break;
            }
            let doc = &idx.docs()[pos];
            let home = is_homepage(doc);
            let path = reqwest::Url::parse(&doc.url)
                .map(|u| u.path().to_lowercase())
                .unwrap_or_default();
            let listing = home
                || ["/topic/", "/label/", "/tag/", "/category/", "/author/", "/archive"]
                    .iter()
                    .any(|p| path.contains(p));
            if (pass == 0 && listing) || (pass == 1 && !listing) {
                continue;
            }
            let dom = doc.domain.trim_start_matches("www.").to_lowercase();
            let count = per_domain.entry(dom).or_insert(0);
            if *count >= 2 {
                continue;
            }
            *count += 1;
            let mut s = AiAgent::source_from_doc(sources.len() + 1, doc, idx.doc_topic(pos));
            // Read the actual page text: prefer complete query-relevant
            // sentences from the indexed body/meta over the shortened SERP
            // snippet, so the answer is grounded in real page content.
            let excerpt = ai_excerpt(idx, pos, &terms, q);
            let chosen = if excerpt.chars().count() >= 45 {
                excerpt
            } else if !s.snippet.trim().is_empty() {
                s.snippet.clone()
            } else {
                excerpt
            };
            s.snippet = chosen.chars().take(360).collect();
            if s.snippet.is_empty() && s.title.is_empty() {
                continue;
            }
            sources.push(s);
        }
    }
    AiRetrieval {
        sources,
        topic: intel.topic,
        lang: if intel.lang == "und" { "fa".into() } else { intel.lang },
        ..Default::default()
    }
}

/// Full search-agent retrieval: query understanding → multi-query plan →
/// focused sub-queries → passage reranking → adaptive refinement → source
/// excerpts. Each selected passage becomes a numbered `AiSource`.
fn retrieve_for_ai_with_progress(
    idx: &Index,
    q: &str,
    max_sources: usize,
    history: &[(String, String)],
    progress: Option<&(dyn Fn(&str, &str) + Send + Sync)>,
    safe_search: bool,
) -> AiRetrieval {
    let max_sources = max_sources.clamp(1, 12);
    let agent =
        ai_pipeline::retrieve_with_safe(idx, q, max_sources, history, progress, safe_search);
    let plan = &agent.plan;
    let mut terms = plan.key_terms.clone();
    if terms.is_empty() {
        terms = scoring_terms(&parse_query(&plan.effective_query));
    }
    let mut sources: Vec<AiSource> = Vec::new();
    for passage in &agent.passages {
        if sources.len() >= max_sources {
            break;
        }
        let pos = passage.pos;
        let doc = &idx.docs()[pos];
        let mut s = AiAgent::source_from_doc(sources.len() + 1, doc, idx.doc_topic(pos));
        // Give the agent real answer-bearing page text, not a SERP teaser.
        let excerpt = ai_excerpt(idx, pos, &terms, &plan.effective_query);
        let chosen = if excerpt.chars().count() >= 45 {
            excerpt
        } else if !s.snippet.trim().is_empty() {
            s.snippet.clone()
        } else {
            excerpt
        };
        s.snippet = chosen.chars().take(420).collect();
        if s.snippet.is_empty() && s.title.is_empty() {
            continue;
        }
        sources.push(s);
    }
    if sources.is_empty() {
        return retrieve_for_ai_legacy(idx, q, max_sources, safe_search);
    }
    AiRetrieval {
        sources,
        topic: plan.topic.clone(),
        lang: plan.language.clone(),
        intent: plan.intent.clone(),
        confidence: agent.confidence,
        sufficient: agent.sufficient,
        queries: plan.queries.len(),
        rounds: agent.rounds,
    }
}

fn retrieve_for_ai(idx: &Index, q: &str, max_sources: usize) -> AiRetrieval {
    retrieve_for_ai_with_progress(idx, q, max_sources, &[], None, false)
}

fn retrieve_for_ai_safe(
    idx: &Index,
    q: &str,
    max_sources: usize,
    safe_search: bool,
) -> AiRetrieval {
    retrieve_for_ai_with_progress(idx, q, max_sources, &[], None, safe_search)
}

/// Retrieve sources strictly from the local Begard index. The AI agent never
/// fetches arbitrary external pages; it can only search the index through the
/// `search_begard` tool (see `make_search_fn`). Progress messages are emitted
/// through `progress` as pipeline stages complete.
/// Precision/news questions benefit from reading the actual source page
/// rather than a possibly stale indexed snippet. Pure gate for tests.
fn should_live_web_fetch(intent: &str) -> bool {
    matches!(intent, "news" | "factual")
}

/// Optional live page enrichment for precise/news questions: when
/// `AI_AGENT_WEB_FETCH` is enabled, fast-fetch the top source page(s) within
/// the configured timeout and replace the snippet with query-relevant page
/// text. This powers both the LLM answer and the extractive fallback, while
/// retaining indexed snippets whenever a fetch fails.
async fn enrich_sources_with_live_fetch(
    state: &Arc<AppState>,
    q: &str,
    mut retrieval: AiRetrieval,
    progress: Option<&(dyn Fn(&str, &str) + Send + Sync)>,
) -> AiRetrieval {
    if !state.ai.config.web_fetch
        || !should_live_web_fetch(&retrieval.intent)
        || retrieval.sources.is_empty()
    {
        return retrieval;
    }
    if let Some(p) = progress {
        p(
            "fetching",
            "در حال خواندن صفحه‌های مرتبط برای جزئیات دقیق/تازه…",
        );
    }
    let terms = scoring_terms(&parse_query(q));
    let max_pages = if retrieval.intent == "news" { 3 } else { 2 };
    let timeout = state.ai.config.fetch_timeout_ms;
    let mut set: JoinSet<(usize, Option<fetch::FetchedPage>)> = JoinSet::new();
    for (i, s) in retrieval.sources.iter().take(max_pages).enumerate() {
        if s.url.trim().is_empty() {
            continue;
        }
        let url = s.url.clone();
        let terms = terms.clone();
        set.spawn(async move {
            let page = fetch::fetch_page(&url, &terms, timeout, 1600).await;
            (i, page)
        });
    }
    while let Some(joined) = set.join_next().await {
        if let Ok((i, Some(page))) = joined {
            if let Some(s) = retrieval.sources.get_mut(i) {
                let text = page.text.trim();
                if text.chars().count() >= 60 {
                    s.snippet = text.chars().take(1200).collect();
                    if s.title.trim().is_empty() && !page.title.trim().is_empty() {
                        s.title = page.title.chars().take(140).collect();
                    }
                }
            }
        }
    }
    retrieval
}

/// Extract explicit public http(s) URLs from the user's query (bounded 3).
fn query_urls(q: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tok in q.split_whitespace() {
        let cleaned = tok.trim_matches(|c: char| {
            matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | '«' | '»' | '"' | '\'' | ',' | '،' | ';' | '؛' | '.' | '!' | '؟' | '?')
        });
        if !(cleaned.starts_with("http://") || cleaned.starts_with("https://")) {
            continue;
        }
        let Ok(parsed) = reqwest::Url::parse(cleaned) else { continue };
        let Some(host) = parsed.host_str() else { continue };
        if crate::fetch::is_blocked_host(host) {
            continue;
        }
        let url = parsed.to_string();
        if !out.contains(&url) {
            out.push(url);
            if out.len() >= 3 {
                break;
            }
        }
    }
    out
}

/// Top 50 local results as a JSON-able candidate list for the AI to choose
/// which sites to read / assess.
fn build_ai_site_candidates(
    idx: &Index,
    q: &str,
    safe_search: bool,
) -> Vec<ai_sort::SortCandidate> {
    let hits = idx.search_safe(q, 50, safe_search);
    hits.iter()
        .enumerate()
        .map(|(i, (pos, _))| {
            let doc = &idx.docs()[*pos];
            let snippet_src = if !doc.meta_desc.trim().is_empty() {
                format!("{} {}", doc.meta_desc, doc.body)
            } else {
                doc.body.clone()
            };
            ai_sort::SortCandidate {
                index: i + 1,
                title: ai_sort::clean_snippet(&doc.title, 140),
                url: doc.url.clone(),
                domain: doc.domain.clone(),
                snippet: ai_sort::clean_snippet(&snippet_src, 260),
            }
        })
        .collect()
}

async fn retrieve_for_ai_live(
    state: &Arc<AppState>,
    q: &str,
    max_sources: usize,
    history: &[(String, String)],
    progress: Option<Arc<dyn Fn(&str, &str) + Send + Sync>>,
    safe_search: bool,
) -> AiRetrieval {
    let web_fetch_on = state.effective_web_fetch();
    let rescue_on = state.effective_rescue();
    let (mut retrieval, mut candidates): (AiRetrieval, Vec<ai_sort::SortCandidate>) = {
        let idx = state.index.read().await;
        let retrieval = retrieve_for_ai_with_progress(
            &idx,
            q,
            max_sources,
            history,
            progress.as_deref(),
            safe_search,
        );
        let candidates = build_ai_site_candidates(&idx, q, safe_search);
        (retrieval, candidates)
    };

    // When the local index has too few sources / weak evidence, the search
    // agent also uses the keyless external web search + crawl/index rescue
    // (same tool as AI sorting, no Google/API keys), then re-runs retrieval.
    let min_results = state.ai.config.rescue_min_results;
    let sparse = min_results > 0 && candidates.len() < min_results;
    if rescue_on
        && query_urls(q).is_empty()
        && (retrieval.sources.is_empty() || !retrieval.sufficient || sparse)
        && !rescue_cooling(state, q)
    {
        if let Some(ext_q) = search_rescue::external_query(q, None) {
            if let Some(p) = progress.as_deref() {
                p(
                    "rescuing",
                    "نتیجه‌های محلی کم بود؛ در حال جست‌وجوی بیرونی و ایندکس صفحه‌های تازه…",
                );
            }
            let outcome = perform_web_rescue(state, &ext_q, safe_search).await;
            if outcome.indexed > 0 {
                let idx = state.index.read().await;
                retrieval = retrieve_for_ai_with_progress(
                    &idx,
                    q,
                    max_sources,
                    history,
                    progress.as_deref(),
                    safe_search,
                );
                candidates = build_ai_site_candidates(&idx, q, safe_search);
            } else {
                mark_rescue_cooldown(state, q);
            }
        }
    }

    let mut fetched_sources: Vec<AiSource> = Vec::new();
    // Cap the live fetch budget so AI answers stay snappy even when a site
    // is unreachable; pages are fetched concurrently.
    let timeout = state.ai.config.fetch_timeout_ms.min(4500);

    // If the user explicitly pasted URL(s), really fetch those full pages
    // first and make them the primary numbered sources.
    let explicit_urls = query_urls(q);
    if !explicit_urls.is_empty() && web_fetch_on {
        if let Some(p) = progress.as_deref() {
            p(
                "fetching",
                &format!("در حال خواندن متن کامل {} نشانی داده‌شده از وب…", explicit_urls.len()),
            );
        }
        let mut set: JoinSet<Option<fetch::FetchedPage>> = JoinSet::new();
        for url in &explicit_urls {
            let url = url.clone();
            set.spawn(async move { fetch::fetch_page_full(&url, timeout, 5000).await });
        }
        while let Some(joined) = set.join_next().await {
            if let Ok(Some(page)) = joined {
                let domain = reqwest::Url::parse(&page.url)
                    .ok()
                    .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
                    .unwrap_or_default();
                if fetched_sources.iter().any(|s| s.url == page.url) {
                    continue;
                }
                if safe_search
                    && safe_search::classify_parts(
                        &domain,
                        &page.url,
                        &page.title,
                        "",
                        &page.text,
                    )
                    .unsafe_flag
                {
                    continue;
                }
                fetched_sources.push(AiSource {
                    index: 0,
                    title: if page.title.trim().is_empty() { domain.clone() } else { page.title.chars().take(140).collect() },
                    url: page.url,
                    domain,
                    snippet: page.text,
                    topic: retrieval.topic.clone(),
                    lang: retrieval.lang.clone(),
                    ..Default::default()
                });
            }
        }
    }

    // AI-assisted web reading: hand the top 50 candidate sites as JSON to the
    // model, let it rank/choose which few are relevant, fetch those real pages
    // and extract their full readable text for the final answer.
    if web_fetch_on && !candidates.is_empty() && (explicit_urls.is_empty() || fetched_sources.len() < 3) {
        if let Some(p) = progress.as_deref() {
            p(
                "selecting",
                &format!(
                    "در حال ارسال {} نتیجهٔ برتر به‌صورت JSON به هوش مصنوعی برای انتخاب سایت‌های مرتبط…",
                    candidates.len()
                ),
            );
        }
        let want = max_sources.clamp(2, 4).min(candidates.len());
        let positions = match ai_sort::sort_with_llm(
            &state.ai.config,
            q,
            &candidates,
            state.ai.config.sort_timeout_secs.min(4),
        )
        .await
        {
            Ok(order) => order,
            Err(_) => ai_sort::heuristic_order(q, &candidates),
        };
        // Pick the AI's top sites, preferring distinct domains for diversity.
        let mut chosen: Vec<usize> = Vec::new();
        let mut seen_domains: Vec<String> = Vec::new();
        for &pos in &positions {
            if chosen.len() >= want || pos >= candidates.len() {
                break;
            }
            let dom = candidates[pos].domain.to_lowercase();
            if !seen_domains.contains(&dom) {
                seen_domains.push(dom);
                chosen.push(pos);
            }
        }
        for &pos in &positions {
            if chosen.len() >= want || pos >= candidates.len() {
                break;
            }
            if !chosen.contains(&pos) {
                chosen.push(pos);
            }
        }
        if let Some(p) = progress.as_deref() {
            p(
                "fetching",
                &format!(
                    "هوش مصنوعی {} سایت مرتبط را انتخاب کرد؛ در حال استخراج متن کامل آن‌ها…",
                    chosen.len()
                ),
            );
        }
        let mut set: JoinSet<(usize, Option<fetch::FetchedPage>)> = JoinSet::new();
        for &pos in &chosen {
            let url = candidates[pos].url.clone();
            set.spawn(async move {
                let page = fetch::fetch_page_full(&url, timeout, 5000).await;
                (pos, page)
            });
        }
        let mut fetched_by_pos: Vec<(usize, fetch::FetchedPage)> = Vec::new();
        while let Some(joined) = set.join_next().await {
            if let Ok((pos, Some(page))) = joined {
                fetched_by_pos.push((pos, page));
            }
        }
        // Keep the AI selection order in the final source list.
        fetched_by_pos.sort_by_key(|(pos, _)| chosen.iter().position(|c| c == pos).unwrap_or(usize::MAX));
        for (pos, page) in fetched_by_pos {
            if fetched_sources.iter().any(|s| s.url == page.url) {
                continue;
            }
            let cand = &candidates[pos];
            let domain = reqwest::Url::parse(&page.url)
                .ok()
                .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| cand.domain.clone());
            if safe_search
                && safe_search::classify_parts(&domain, &page.url, &page.title, "", &page.text)
                    .unsafe_flag
            {
                continue;
            }
            fetched_sources.push(AiSource {
                index: 0,
                title: if page.title.trim().is_empty() { cand.title.clone() } else { page.title.chars().take(160).collect() },
                url: page.url,
                domain,
                snippet: page.text,
                topic: retrieval.topic.clone(),
                lang: retrieval.lang.clone(),
                ..Default::default()
            });
        }
    }

    if !fetched_sources.is_empty() {
        let mut merged = fetched_sources;
        // Supplement with indexed snippets when page fetching succeeded for
        // fewer than the configured number of sources.
        for s in retrieval.sources.drain(..) {
            if !merged.iter().any(|x| x.url == s.url) {
                merged.push(s);
            }
        }
        merged.truncate(max_sources.clamp(2, 4));
        for (i, s) in merged.iter_mut().enumerate() {
            s.index = i + 1;
        }
        retrieval.sources = merged;
        return retrieval;
    }
    enrich_sources_with_live_fetch(state, q, retrieval, progress.as_deref()).await
}

/// Build the `search_begard` tool callback bound to the live index.
fn make_search_fn(state: &Arc<AppState>, max_sources: usize, safe_search: bool) -> SearchFn {
    let index = state.index.clone();
    let cap = max_sources.max(1);
    std::sync::Arc::new(move |q: String, top_k: usize| {
        let index = index.clone();
        let k = top_k.clamp(1, cap);
        Box::pin(async move {
            let idx = index.read().await;
            retrieve_for_ai_safe(&idx, &q, k, safe_search).sources
        })
    })
}

/// Non-streaming overview answer (used by the JSON API and CLI).
pub async fn ai_answer_json(state: &Arc<AppState>, q: &str) -> Value {
    let safe_search = state.resolve_safe_search(None);
    ai_answer_json_with_safe(state, q, safe_search).await
}

/// Non-streaming overview answer with an explicit effective Safe Search mode.
pub async fn ai_answer_json_with_safe(
    state: &Arc<AppState>,
    q: &str,
    safe_search: bool,
) -> Value {
    let q = q.trim();
    if q.is_empty() {
        return json!({ "error": "q is required" });
    }
    if !q.chars().any(|c| c.is_alphanumeric()) {
        let answer = "لطفاً پرسشتان را کامل بنویسید؛ پیام شما فقط نشانه‌گذاری است.".to_string();
        return json!({
            "query": q,
            "answer": answer,
            "sources": [],
            "followups": [],
            "cached": false,
            "used_llm": false,
        });
    }
    if !state.effective_search_agent() {
        return json!({
            "query": q,
            "answer": "",
            "sources": [],
            "followups": [],
            "disabled": true,
            "error": "search agent disabled; enable search agent (start serve with --search-agent or admin settings)",
        });
    }
    let key = ov_cache_key(q, safe_search);
    if state.ai.config.cache_enabled {
        let cached = state.store.lock().ok().and_then(|st| st.get_ai_cache(&key));
        if let Some((answer, sources_json)) = cached {
            if let Ok(mut st) = state.ai_status.lock() {
                st.cache_hits += 1;
            }
            let sources: Value = serde_json::from_str(&sources_json).unwrap_or(json!([]));
            return json!({
                "query": q,
                "answer": answer,
                "sources": sources,
                "followups": AiAgent::followups(q, ""),
                "cached": true,
                "used_llm": false,
            });
        }
    }
    let (tx, mut rx) = mpsc::channel::<AiEvent>(1024);
    let t0 = std::time::Instant::now();
    let retrieval = {
        let ptx = tx.clone();
        let progress: Arc<dyn Fn(&str, &str) + Send + Sync> = Arc::new(move |step, text| {
            let _ = ptx.try_send(AiEvent::Status {
                step: step.to_string(),
                text: text.to_string(),
            });
        });
        retrieve_for_ai_live(
            &state,
            q,
            state.ai.config.max_sources,
            &[],
            Some(progress),
            safe_search,
        )
        .await
    };
    let search_fn = make_search_fn(&state, state.ai.config.max_sources, safe_search);
    let gen_fut = state.ai.generate(
        AnswerMode::Overview,
        q,
        retrieval.sources.clone(),
        &[],
        &retrieval.topic,
        &retrieval.lang,
        Some(search_fn),
        tx,
    );
    let drain = async {
        while rx.recv().await.is_some() {}
    };
    let (res, _) = tokio::join!(gen_fut, drain);
    let took = t0.elapsed().as_millis() as u64;
    {
        let mut st = state.ai_status.lock().unwrap();
        st.requests += 1;
        st.last_query = q.to_string();
        st.last_took_ms = took;
        st.last_used_llm = res.used_llm;
        if res.used_llm {
            st.llm_ok += 1;
        } else {
            st.fallback += 1;
        }
        if let Some(e) = &res.error {
            st.errors += 1;
            st.last_error = Some(e.clone());
        }
    }
    let final_sources = if res.sources.is_empty() {
        retrieval.sources.clone()
    } else {
        res.sources.clone()
    };
    if state.ai.config.cache_enabled && !res.text.is_empty() {
        let sj = serde_json::to_string(&final_sources).unwrap_or_else(|_| "[]".into());
        if let Ok(st) = state.store.lock() {
            st.put_ai_cache(&key, &res.text, &sj);
        }
    }
    json!({
        "query": q,
        "answer": res.text,
        "sources": final_sources,
        "followups": res.followups,
        "used_llm": res.used_llm,
        "model": res.model,
        "error": res.error,
        "took_ms": took,
        "cached": false,
        "search": {
            "intent": retrieval.intent,
            "topic": retrieval.topic,
            "confidence": retrieval.confidence,
            "sufficient": retrieval.sufficient,
            "queries": retrieval.queries,
            "rounds": retrieval.rounds,
        },
    })
}

async fn api_ai_overview(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Response {
    if !state.effective_search_agent() {
        return json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "search agent disabled; enable it with --search-agent or admin settings",
        );
    }
    let q = p.get("q").cloned().unwrap_or_default();
    let safe_requested = parse_safe_search_param(p.get("safe_search"));
    let safe_search = state.resolve_safe_search(safe_requested);
    Json(ai_answer_json_with_safe(&state, &q, safe_search).await).into_response()
}

async fn api_ai_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let status = state.ai_status.lock().unwrap().clone();
    let control = state.control_snapshot();
    let available = state.effective_search_agent();
    let ai_sort = state.effective_ai_sort();
    let web_fetch = state.effective_web_fetch();
    let rescue = state.effective_rescue();
    let mut cfg = state.ai.config.public_info();
    if let Some(o) = cfg.as_object_mut() {
        o.insert("enabled".into(), json!(available));
        o.insert("ai_sort".into(), json!(ai_sort));
        o.insert("web_fetch".into(), json!(web_fetch));
        o.insert("rescue".into(), json!(rescue));
        o.insert("safe_search_forced".into(), json!(control.safe_search_forced));
    }
    Json(json!({
        "available": available,
        "config": cfg,
        "safe_search_forced": control.safe_search_forced,
        "effective": {
            "search_agent": available,
            "ai_sort": ai_sort,
            "web_fetch": web_fetch,
            "rescue": rescue,
            "sorter_agent": state.effective_sorter_agent(),
            "finder_helper_agent": state.effective_finder_helper_agent(),
            "result_agent": state.effective_result_agent(),
            "safe_search_forced": control.safe_search_forced,
        },
        "status": status,
    }))
}

/// Public search configuration for the SPA (Safe Search lock state and
/// effective optional feature flags after live admin overrides).
async fn api_search_config(State(state): State<Arc<AppState>>) -> Json<Value> {
    let control = state.control_snapshot();
    Json(json!({
        "ok": true,
        "safe_search_forced": control.safe_search_forced,
        "safe_search_default": true,
        "effective": {
            "search_agent": state.effective_search_agent(),
            "ai_sort": state.effective_ai_sort(),
            "web_fetch": state.effective_web_fetch(),
            "rescue": state.effective_rescue(),
            "sorter_agent": state.effective_sorter_agent(),
            "finder_helper_agent": state.effective_finder_helper_agent(),
            "result_agent": state.effective_result_agent(),
        },
    }))
}

/// Cache key prefix for non-streamed and streamed AI Overview answers.
/// Keyed by Safe Search mode so safe and unrestricted answers never mix.
const OV_CACHE_PREFIX: &str = "ov:13:";

fn ov_cache_key(q: &str, safe_search: bool) -> String {
    format!(
        "{OV_CACHE_PREFIX}{}:{}",
        if safe_search { "safe" } else { "open" },
        q.trim().to_lowercase()
    )
}

fn sse_response(rx: mpsc::Receiver<AiEvent>) -> Response {
    let body_stream = stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|ev| {
            let data = serde_json::to_string(&ev).unwrap_or_else(|_| "{\"type\":\"error\"}".into());
            (
                Ok::<_, std::convert::Infallible>(format!("data: {data}\n\n")),
                rx,
            )
        })
    });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("X-Accel-Buffering", "no")
        .body(Body::from_stream(body_stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Server-Sent Events stream for AI Overview and AI Mode chat.
///
/// The SSE response is returned immediately; retrieval, live page fetching and
/// generation run in a background task and push progress events as they
/// happen, so the client never waits in silence for the first byte.
async fn api_ai_stream(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let q = p.get("q").cloned().unwrap_or_default().trim().to_string();
    if !state.effective_search_agent() {
        return json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "search agent disabled; enable it with --search-agent or admin settings",
        );
    }
    let safe_requested = parse_safe_search_param(p.get("safe_search"));
    let safe_search = state.resolve_safe_search(safe_requested);
    if q.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "q is required");
    }
    let mode = if p.get("mode").map(|m| m == "chat").unwrap_or(false) {
        AnswerMode::Chat
    } else {
        AnswerMode::Overview
    };
    if !q.chars().any(|c| c.is_alphanumeric()) {
        let (tx, rx) = mpsc::channel::<AiEvent>(8);
        tokio::spawn(async move {
            let _ = tx
                .send(AiEvent::Delta {
                    text: "لطفاً پرسشتان را کامل بنویسید؛ پیام شما فقط نشانه‌گذاری است.".into(),
                })
                .await;
            let _ = tx
                .send(AiEvent::Done {
                    thread_id: None,
                    message_id: None,
                    model: "local".into(),
                    used_llm: false,
                    took_ms: 0,
                    followups: Vec::new(),
                })
                .await;
        });
        return sse_response(rx);
    }
    let (user_key, _user) = identity_key(&state, &headers);
    let mut history: Vec<(String, String)> = Vec::new();
    let mut thread_id: Option<i64> = None;
    if mode == AnswerMode::Chat {
        let requested: Option<i64> = p.get("thread").and_then(|s| s.parse::<i64>().ok());
        let store = state.store.lock().unwrap();
        let tid = match requested {
            Some(id) if store.get_thread(id, &user_key).is_some() => id,
            _ => store.create_thread(&user_key, "", "ai").unwrap_or(0),
        };
        if tid > 0 {
            for m in store.list_messages(tid) {
                if m.role == "user" || m.role == "assistant" {
                    history.push((m.role, m.content));
                }
            }
            let _ = store.add_message(tid, "user", &q, "[]");
            let title: String = if q.chars().count() > 70 {
                format!("{}…", q.chars().take(70).collect::<String>())
            } else {
                q.clone()
            };
            store.touch_thread(tid, &user_key, Some(&title));
            store.log_user_search(&user_key, &q);
            thread_id = Some(tid);
        }
    }

    let (tx, rx) = mpsc::channel::<AiEvent>(1024);

    // Fast path: replay a cached AI Overview answer instantly from SQLite.
    if mode == AnswerMode::Overview && state.ai.config.cache_enabled {
        let key = ov_cache_key(&q, safe_search);
        let cached = state.store.lock().ok().and_then(|st| st.get_ai_cache(&key));
        if let Some((answer, sources_json)) = cached {
            if let Ok(mut st) = state.ai_status.lock() {
                st.cache_hits += 1;
            }
            let sources: Vec<AiSource> = serde_json::from_str(&sources_json).unwrap_or_default();
            tokio::spawn(async move {
                if !sources.is_empty() {
                    let _ = tx.send(AiEvent::Sources { sources }).await;
                }
                let _ = tx.send(AiEvent::Delta { text: answer }).await;
                let _ = tx
                    .send(AiEvent::Done {
                        thread_id: None,
                        message_id: None,
                        model: "cache".into(),
                        used_llm: false,
                        took_ms: 0,
                        followups: AiAgent::followups(&q, ""),
                    })
                    .await;
            });
            return sse_response(rx);
        }
    }

    let state2 = state.clone();
    let q2 = q.clone();
    let history2 = history.clone();
    tokio::spawn(async move {
        let ptx = tx.clone();
        let progress: Arc<dyn Fn(&str, &str) + Send + Sync> = Arc::new(move |step, text| {
            let _ = ptx.try_send(AiEvent::Status {
                step: step.to_string(),
                text: text.to_string(),
            });
        });
        let retrieval = retrieve_for_ai_live(
            &state2,
            &q2,
            state2.ai.config.max_sources,
            if mode == AnswerMode::Chat { &history2 } else { &[] },
            Some(progress),
            safe_search,
        )
        .await;
        let search_fn = make_search_fn(&state2, state2.ai.config.max_sources, safe_search);
        let t0 = std::time::Instant::now();
        {
            let mut st = state2.ai_status.lock().unwrap();
            st.requests += 1;
            st.active_streams += 1;
            st.last_query = q2.clone();
        }
        let topic = retrieval.topic.clone();
        let lang = retrieval.lang.clone();
        let sources = retrieval.sources.clone();
        let res: AiResult = state2
            .ai
            .generate(
                mode,
                &q2,
                sources.clone(),
                &history2,
                &topic,
                &lang,
                Some(search_fn),
                tx.clone(),
            )
            .await;
        let took = t0.elapsed().as_millis() as u64;
        let final_sources = if res.sources.is_empty() {
            sources.clone()
        } else {
            res.sources.clone()
        };
        {
            let mut st = state2.ai_status.lock().unwrap();
            st.active_streams = st.active_streams.saturating_sub(1);
            st.last_took_ms = took;
            st.last_used_llm = res.used_llm;
            if res.used_llm {
                st.llm_ok += 1;
            } else {
                st.fallback += 1;
            }
            if let Some(e) = &res.error {
                st.errors += 1;
                st.last_error = Some(e.clone());
            }
        }
        let mut message_id: Option<i64> = None;
        let mut thread_out: Option<i64> = None;
        if mode == AnswerMode::Chat {
            if let Some(tid) = thread_id {
                thread_out = Some(tid);
                let sj = serde_json::to_string(&final_sources).unwrap_or_else(|_| "[]".into());
                let store = state2.store.lock().unwrap();
                message_id = store.add_message(tid, "assistant", &res.text, &sj).ok();
                store.touch_thread(tid, &user_key, None);
                store.log_user_search(&user_key, &q2);
            }
        } else if state2.ai.config.cache_enabled && !res.text.is_empty() {
            let key = ov_cache_key(&q2, safe_search);
            let sj = serde_json::to_string(&final_sources).unwrap_or_else(|_| "[]".into());
            if let Ok(store) = state2.store.lock() {
                store.put_ai_cache(&key, &res.text, &sj);
            }
        }
        let _ = tx
            .send(AiEvent::Done {
                thread_id: thread_out,
                message_id,
                model: res.model.clone(),
                used_llm: res.used_llm,
                took_ms: took,
                followups: res.followups.clone(),
            })
            .await;
    });
    sse_response(rx)
}

async fn api_ai_threads(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Json<Value> {
    let (key, _) = identity_key(&state, &headers);
    let threads = state.store.lock().unwrap().list_threads(&key, 100);
    Json(json!({ "threads": threads }))
}

async fn api_ai_thread_create(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Response {
    let (key, _) = identity_key(&state, &headers);
    let mut title = v
        .get("title")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let mode = v.get("mode").and_then(|x| x.as_str()).unwrap_or("ai");
    let mode = if mode == "overview" { "overview" } else { "ai" };
    // Optional seed messages: lets the results-page AI Overview hand its
    // already-generated answer (and sources) to AI Mode so "Continue chat"
    // continues the conversation instead of starting a brand-new chat.
    let messages: Vec<(String, String, String)> = v
        .get("messages")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .take(20)
                .filter_map(|m| {
                    let role = m.get("role").and_then(|x| x.as_str())?;
                    if role != "user" && role != "assistant" {
                        return None;
                    }
                    let content = m.get("content").and_then(|x| x.as_str())?.trim();
                    if content.is_empty() {
                        return None;
                    }
                    let content: String = content.chars().take(50_000).collect();
                    let sources = m.get("sources").cloned().unwrap_or(json!([]));
                    let sj = serde_json::to_string(&sources).unwrap_or_else(|_| "[]".into());
                    Some((role.to_string(), content, sj))
                })
                .collect()
        })
        .unwrap_or_default();
    if title.is_empty() {
        if let Some((_, first, _)) = messages.iter().find(|(r, _, _)| r == "user") {
            title = if first.chars().count() > 70 {
                format!("{}…", first.chars().take(70).collect::<String>())
            } else {
                first.clone()
            };
        }
    }
    let created = {
        let store = state.store.lock().unwrap();
        store.create_thread(&key, &title, mode).and_then(|id| {
            for (role, content, sources_json) in &messages {
                store.add_message(id, role, content, sources_json)?;
            }
            if !messages.is_empty() {
                store.touch_thread(id, &key, None);
            }
            store
                .get_thread(id, &key)
                .ok_or_else(|| "thread creation failed".to_string())
        })
    };
    match created {
        Ok(thread) => json_auth_ok(json!({ "ok": true, "thread": thread }), None),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

async fn api_ai_thread_get(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let (key, _) = identity_key(&state, &headers);
    let store = state.store.lock().unwrap();
    let Some(thread) = store.get_thread(id, &key) else {
        return json_error(StatusCode::NOT_FOUND, "گفتگو پیدا نشد.");
    };
    let messages: Vec<Value> = store
        .list_messages(id)
        .into_iter()
        .map(|m| {
            let sources: Value = serde_json::from_str(&m.sources_json).unwrap_or(json!([]));
            json!({
                "id": m.id,
                "role": m.role,
                "content": m.content,
                "sources": sources,
                "created_at": m.created_at,
            })
        })
        .collect();
    Json(json!({ "thread": thread, "messages": messages })).into_response()
}

async fn api_ai_thread_delete(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let (key, _) = identity_key(&state, &headers);
    let ok = state.store.lock().unwrap().delete_thread(id, &key);
    if ok {
        Json(json!({ "ok": true })).into_response()
    } else {
        json_error(StatusCode::NOT_FOUND, "گفتگو پیدا نشد.")
    }
}

async fn api_ai_thread_rename(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(v): Json<Value>,
) -> Response {
    let (key, _) = identity_key(&state, &headers);
    let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("").trim();
    if title.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "عنوان خالی است.");
    }
    let ok = state.store.lock().unwrap().rename_thread(id, &key, title);
    if ok {
        Json(json!({ "ok": true })).into_response()
    } else {
        json_error(StatusCode::NOT_FOUND, "گفتگو پیدا نشد.")
    }
}

async fn api_ai_feedback(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Response {
    let (key, _) = identity_key(&state, &headers);
    let message_id = v.get("message_id").and_then(|x| x.as_i64()).unwrap_or(0);
    let value = v.get("value").and_then(|x| x.as_i64()).unwrap_or(0);
    if message_id <= 0 || !(-1..=1).contains(&value) {
        return json_error(StatusCode::BAD_REQUEST, "بازخورد نامعتبر است.");
    }
    let ok = state.store.lock().unwrap().set_message_feedback(message_id, &key, value);
    if ok {
        Json(json!({ "ok": true })).into_response()
    } else {
        json_error(StatusCode::NOT_FOUND, "پیام پیدا نشد.")
    }
}

async fn api_notebooks(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Json<Value> {
    let (key, _) = identity_key(&state, &headers);
    let notebooks = state.store.lock().unwrap().list_notebooks(&key);
    Json(json!({ "notebooks": notebooks }))
}

async fn api_notebook_create(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Response {
    let (key, _) = identity_key(&state, &headers);
    let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("").trim();
    let res = state.store.lock().unwrap().create_notebook(&key, title);
    match res {
        Ok(id) => Json(json!({ "ok": true, "id": id })).into_response(),
        Err(e) => json_error(StatusCode::BAD_REQUEST, &e),
    }
}

async fn api_notebook_delete(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let (key, _) = identity_key(&state, &headers);
    let ok = state.store.lock().unwrap().delete_notebook(id, &key);
    if ok {
        Json(json!({ "ok": true })).into_response()
    } else {
        json_error(StatusCode::NOT_FOUND, "دفترچه پیدا نشد.")
    }
}

async fn api_note_create(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(v): Json<Value>,
) -> Response {
    let (key, _) = identity_key(&state, &headers);
    let content = v.get("content").and_then(|x| x.as_str()).unwrap_or("");
    let res = state.store.lock().unwrap().add_note(id, &key, content);
    match res {
        Ok(nid) => Json(json!({ "ok": true, "id": nid })).into_response(),
        Err(e) => json_error(StatusCode::BAD_REQUEST, &e),
    }
}

async fn api_note_delete(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((_id, note_id)): Path<(i64, i64)>,
) -> Response {
    let (key, _) = identity_key(&state, &headers);
    let ok = state.store.lock().unwrap().delete_note(note_id, &key);
    if ok {
        Json(json!({ "ok": true })).into_response()
    } else {
        json_error(StatusCode::NOT_FOUND, "یادداشت پیدا نشد.")
    }
}

async fn api_features() -> Json<serde_json::Value> {
    let all = crate::features::all_features();
    let new_count = all.iter().filter(|f| f.new_in_this_pass).count();
    Json(serde_json::json!({
        "total": all.len(),
        "new_in_this_pass": new_count,
        "features": all,
    }))
}

// ---------------------------------------------------------------------------
// Frontend (SSR + progressive-enhancement JS). Clean search-product design:
// flat result list (no boxes), SVG icons, CSS variables with dark theme,
// keyboard-accessible suggestions, recent searches, "/" focus shortcut.

const CSS: &str = r#"
@font-face{font-family:'Vazirmatn';src:url('/fonts/Vazir.woff') format('woff');font-weight:normal;font-style:normal;font-display:swap}
:root{--bg:#fff;--ink:#202124;--muted:#5f6368;--faint:#80868b;--line:#e8eaed;--link:#1558d6;--link-visited:#681da8;--brand:#8b5e3c;--accent:#d4a373;--accent-h:#b5835a;--mark:#ffe9a8;--chip:#f8f9fa;--shadow:0 1px 6px rgba(32,33,36,.28)}
[data-theme=dark]{--bg:#202124;--ink:#e8eaed;--muted:#bdc1c6;--faint:#9aa0a6;--line:#3c4043;--link:#8ab4f8;--link-visited:#c58af9;--mark:#5f4b1f;--chip:#303134;--shadow:0 1px 6px rgba(0,0,0,.5)}
*{box-sizing:border-box}
html{scroll-behavior:smooth}
body{font-family:'Vazirmatn',system-ui,Tahoma,sans-serif;background:var(--bg);color:var(--ink);margin:0;-webkit-font-smoothing:antialiased}
a{color:inherit}
.wrap{max-width:880px;margin:0 auto;padding:0 20px}
button{font-family:inherit}
:focus-visible{outline:2px solid var(--accent);outline-offset:2px;border-radius:6px}
.topbar{display:flex;align-items:center;gap:18px;padding:16px 0 8px}
.brand{display:flex;align-items:center;gap:7px;text-decoration:none;color:var(--brand);font-size:1.35rem;font-weight:800;white-space:nowrap}
.brand svg{width:26px;height:26px}
.iconbtn{margin-inline-start:auto;background:transparent;border:1px solid var(--line);border-radius:999px;width:38px;height:38px;display:flex;align-items:center;justify-content:center;cursor:pointer;color:var(--muted)}
.iconbtn:hover{background:var(--chip)}
.iconbtn svg{width:18px;height:18px}
.searchbox{position:relative;flex:1;max-width:660px}
form.search{display:flex;align-items:center;background:var(--bg);border:1px solid var(--line);border-radius:999px;padding:3px 6px 3px 3px;transition:box-shadow .15s}
form.search:hover{box-shadow:var(--shadow)}
form.search:focus-within{box-shadow:var(--shadow)}
form.search input{flex:1;border:0;padding:10px 14px;font-size:1.05rem;background:transparent;color:var(--ink);outline:none;min-width:0}
form.search .go{background:var(--accent);border:0;color:#fff;width:38px;height:38px;border-radius:50%;display:flex;align-items:center;justify-content:center;cursor:pointer;flex:none}
form.search .go:hover{background:var(--accent-h)}
form.search .go svg{width:18px;height:18px}
.suggest{position:absolute;top:calc(100% + 8px);right:0;left:0;background:var(--bg);border:1px solid var(--line);border-radius:18px;overflow:hidden;display:none;z-index:30;box-shadow:var(--shadow);text-align:right}
.suggest.open{display:block}
.suggest .si{padding:10px 18px;cursor:pointer;display:flex;gap:10px;align-items:center;font-size:.98rem}
.suggest .si svg{width:16px;height:16px;color:var(--faint);flex:none}
.suggest .si.active,.suggest .si:hover{background:var(--chip)}
.hero{text-align:center;margin-top:15vh}
.hero .biglogo{display:flex;align-items:center;justify-content:center;gap:14px;color:var(--brand)}
.hero .biglogo svg{width:56px;height:56px}
.hero h1{font-size:3.6rem;margin:0;font-weight:900;letter-spacing:-1px}
.hero .tag{color:var(--muted);margin:10px 0 26px;font-size:1rem}
.hero .searchbox{margin:0 auto;max-width:640px}
.chips{display:flex;flex-wrap:wrap;gap:8px;justify-content:center;margin-top:20px;align-items:center}
.chips .lab{color:var(--muted);font-size:.9rem}
.chip{background:var(--chip);border:1px solid var(--line);border-radius:999px;padding:6px 16px;cursor:pointer;font-size:.92rem;color:var(--ink);text-decoration:none}
.chip:hover{border-color:var(--accent)}
.statsline{text-align:center;color:var(--faint);font-size:.88rem;margin-top:26px}
.pagefoot{text-align:center;color:var(--faint);font-size:.82rem;margin:56px 0 26px}
.pagefoot a{color:var(--muted);text-decoration:none;margin:0 6px}
.pagefoot a:hover{text-decoration:underline}
.countline{color:var(--muted);font-size:.85rem;margin:6px 0 4px}
.dym{font-size:.95rem;margin:10px 0 6px;color:var(--muted)}
.dym a{color:var(--link);text-decoration:none;font-weight:600}
.dym a:hover{text-decoration:underline}
.results{max-width:660px}
.result{padding:16px 0 14px;border-bottom:1px solid var(--line)}
.result:last-child{border-bottom:0}
.rhead{display:flex;align-items:center;gap:10px;margin-bottom:4px}
.fav{position:relative;overflow:hidden;width:28px;height:28px;border-radius:50%;background:var(--chip);border:1px solid var(--line);color:var(--brand);display:flex;align-items:center;justify-content:center;font-size:.8rem;font-weight:700;flex:none}
.fav img{position:absolute;inset:0;width:100%;height:100%;object-fit:cover;border-radius:50%;background:var(--bg)}
.rsite{font-size:.9rem;line-height:1.35}
.rurl{font-size:.78rem;color:var(--faint);direction:rtl;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:520px}
.rtitle{display:inline-block;font-size:1.28rem;line-height:1.5;color:var(--link);text-decoration:none;font-weight:500;margin-top:2px}
.rtitle:hover{text-decoration:underline}
.rtitle:visited{color:var(--link-visited)}
.snippet{color:var(--muted);font-size:.93rem;line-height:1.85;margin:3px 0 0}
mark{background:var(--mark);color:inherit;padding:0 2px;border-radius:3px}
.badge{display:inline-block;border:1px solid var(--line);border-radius:999px;padding:0 8px;font-size:.7rem;color:var(--faint);margin-inline-start:8px;vertical-align:middle}
.sitelinks{margin-top:10px;border-top:1px solid var(--line);max-width:560px}
.sitelink{display:flex;justify-content:space-between;align-items:center;gap:12px;padding:10px 2px;border-bottom:1px solid var(--line);text-decoration:none}
.sitelink:hover .st{text-decoration:underline}
.sitelink .st{display:block;color:var(--link);font-size:1rem}
.sitelink .sd{display:block;color:var(--muted);font-size:.85rem;margin-top:2px;line-height:1.7}
.sitelink svg{width:16px;height:16px;color:var(--faint);flex:none}
.more{display:inline-block;margin-top:8px;font-size:.85rem;color:var(--brand);text-decoration:none}
.more:hover{text-decoration:underline}
.empty{border:1px solid var(--line);border-radius:16px;padding:26px;margin-top:18px;color:var(--muted);line-height:2}
.pager{display:flex;gap:7px;justify-content:center;margin:26px 0 8px;flex-wrap:wrap}
.pager a{background:var(--bg);border:1px solid var(--line);border-radius:999px;padding:6px 15px;text-decoration:none;color:var(--link);font-size:.92rem}
.pager a.cur{background:var(--brand);border-color:var(--brand);color:#fff}
.related{margin-top:30px}
.related h3{font-size:1rem;color:var(--ink);margin:0 0 10px}
.related .chips{justify-content:flex-start;margin-top:0}
@media(max-width:640px){.hero h1{font-size:2.4rem}.hero .biglogo svg{width:40px;height:40px}.topbar{gap:10px}.brand span{display:none}.rtitle{font-size:1.12rem}.rurl{max-width:260px}}
.searchbox .clearq,.searchbox .voice{background:transparent;border:0;color:var(--muted);cursor:pointer;width:30px;height:30px;border-radius:50%;font-size:.9rem;flex:none}
.searchbox .clearq:hover,.searchbox .voice:hover{background:var(--chip);color:var(--ink)}
.topbar{position:sticky;top:0;background:var(--bg);z-index:20;border-bottom:1px solid var(--line)}
.topactions{display:flex;align-items:center;gap:6px;margin-inline-start:auto}
.topactions .iconbtn{margin-inline-start:0;width:36px;height:36px}
.countline{display:flex;flex-wrap:wrap;gap:8px;align-items:center}
.badge.topic{color:var(--brand);border-color:var(--brand)}
.badge.intent{color:#0b6b3a;border-color:#0b6b3a}
[data-theme=dark] .badge.intent{color:#7ee2a8;border-color:#7ee2a8}
.toolbar{display:flex;flex-wrap:wrap;gap:10px;align-items:center;justify-content:space-between;margin:10px 0 4px;padding:10px 0;border-top:1px solid var(--line);border-bottom:1px solid var(--line)}
.filters{display:flex;flex-wrap:wrap;gap:6px;align-items:center}
.filters .lab{font-size:.78rem;color:var(--faint)}
.facet{border:1px solid var(--line);border-radius:999px;padding:3px 10px;font-size:.78rem;text-decoration:none;color:var(--muted);background:var(--chip)}
.facet:hover{border-color:var(--accent);color:var(--ink)}
.facet.active{background:var(--brand);border-color:var(--brand);color:#fff}
.facet b{font-weight:600;margin-inline-start:4px;opacity:.8}
.sortlinks{display:flex;gap:6px;align-items:center;font-size:.8rem;color:var(--faint)}
.sortlinks a{text-decoration:none;color:var(--muted);padding:3px 9px;border-radius:999px;border:1px solid var(--line)}
.sortlinks a.cur{background:var(--brand);border-color:var(--brand);color:#fff}
.tools{width:100%;margin-top:4px}
.tools summary{cursor:pointer;color:var(--muted);font-size:.84rem;padding:4px 0}
.tools form{display:flex;flex-wrap:wrap;gap:8px;align-items:end;margin-top:8px}
.tools label{display:flex;flex-direction:column;font-size:.74rem;color:var(--faint);gap:3px}
.tools input{font-family:inherit;border:1px solid var(--line);border-radius:8px;padding:6px 9px;background:var(--bg);color:var(--ink);font-size:.84rem;min-width:130px}
.tools button{background:var(--accent);border:0;color:#fff;border-radius:8px;padding:8px 14px;cursor:pointer;font-size:.84rem}
.tools button:hover{background:var(--accent-h)}
.recentchips{display:flex;flex-wrap:wrap;gap:6px;margin:8px 0}
.recentchips .chip{font-size:.8rem;padding:4px 12px}
.topicgrid{display:grid;grid-template-columns:repeat(auto-fill,minmax(190px,1fr));gap:10px;margin:24px 0 8px;text-align:right}
.topiccard{display:flex;flex-direction:column;gap:2px;border:1px solid var(--line);border-radius:14px;padding:10px 12px;text-decoration:none;background:var(--bg)}
.topiccard:hover{border-color:var(--accent)}
.topiccard b{font-size:.88rem;color:var(--link)}
.topiccard span{font-size:.74rem;color:var(--faint)}
.homesechead{font-size:.95rem;color:var(--muted);margin:26px 0 4px;text-align:center}
.helpdlg{border:1px solid var(--line);border-radius:18px;padding:22px;max-width:560px;width:calc(100% - 32px);background:var(--bg);color:var(--ink);box-shadow:var(--shadow)}
.helpdlg::backdrop{background:rgba(0,0,0,.45)}
.helpdlg h3{margin:0 0 10px}
.helpdlg table{width:100%;border-collapse:collapse;font-size:.86rem}
.helpdlg td{padding:6px 4px;border-bottom:1px solid var(--line);vertical-align:top}
.helpdlg code{direction:ltr;display:inline-block;background:var(--chip);padding:2px 6px;border-radius:6px}
.helpdlg .close{float:left;background:transparent;border:1px solid var(--line);border-radius:999px;padding:4px 12px;cursor:pointer;color:var(--muted)}
.skip{position:absolute;right:-9999px;top:8px;background:var(--brand);color:#fff;padding:8px 14px;border-radius:8px;z-index:100;text-decoration:none}
.skip:focus{right:12px}
@media(prefers-reduced-motion:reduce){*{scroll-behavior:auto!important;transition:none!important;animation:none!important}}
@media print{.topbar,.pager,.related,.toolbar,.pagefoot,.suggest,.recentchips{display:none!important}.result{page-break-inside:avoid}}


/* ---- Accounts & top bar ---- */
.homebar{display:flex;align-items:center;gap:8px;padding:14px 0}
.homebar .spacer{flex:1}
.toplink{font-size:.88rem;color:var(--muted);text-decoration:none;padding:6px 10px;border-radius:8px}
.toplink:hover{background:var(--chip);color:var(--ink)}
.signin{font-size:.88rem;padding:7px 16px;border:1px solid var(--line);border-radius:999px;text-decoration:none;color:var(--ink);margin-inline-start:6px}
.signin:hover{background:var(--chip)}
.signup{font-size:.88rem;padding:7px 16px;border-radius:999px;background:var(--brand);color:#fff;text-decoration:none;margin-inline-start:4px}
.signup:hover{filter:brightness(1.08)}
.avatar{display:inline-flex;text-decoration:none;margin-inline-start:6px}
.avatar span{width:34px;height:34px;border-radius:50%;display:grid;place-items:center;color:#fff;font-weight:700;font-size:.9rem;border:2px solid transparent}
.avatar:hover span{box-shadow:var(--shadow)}
form.search .aimode-pill{display:inline-flex;align-items:center;gap:4px;border:1px solid var(--line);background:var(--chip);color:var(--brand);border-radius:999px;padding:6px 12px;font-size:.8rem;cursor:pointer;white-space:nowrap;flex:none;font-family:inherit}
form.search .aimode-pill:hover{border-color:var(--accent);background:var(--bg)}
@media(max-width:640px){form.search .aimode-pill{padding:5px 8px;font-size:.72rem}}
/* ---- Vertical tabs ---- */
.tabs{display:flex;gap:2px;align-items:center;margin:0;padding:0;font-size:.9rem;overflow-x:auto;scrollbar-width:none}
.tab{padding:9px 13px;text-decoration:none;color:var(--muted);border-bottom:2px solid transparent;display:inline-flex;align-items:center;gap:6px;white-space:nowrap}
.tab:hover{color:var(--ink)}
.tab.cur{color:var(--brand);border-bottom-color:var(--brand);font-weight:600}
.tab.ai{color:var(--brand)}
/* ---- Markdown rendering ---- */
.md{line-height:1.95;font-size:.95rem;color:var(--ink)}
.md p{margin:0 0 10px}
.md h1,.md h2,.md h3,.md h4{margin:16px 0 8px;font-weight:700;line-height:1.5}
.md h1{font-size:1.25rem}.md h2{font-size:1.1rem}.md h3{font-size:1rem}.md h4{font-size:.95rem}
.md ul,.md ol{margin:4px 0 10px;padding-inline-start:22px}
.md li{margin:3px 0}
.md a{color:var(--link);text-decoration:none}
.md a:hover{text-decoration:underline}
.md code{direction:ltr;display:inline-block;background:var(--chip);border:1px solid var(--line);border-radius:6px;padding:1px 6px;font-size:.85em;font-family:ui-monospace,Menlo,Consolas,monospace}
.md pre{direction:ltr;text-align:left;background:var(--chip);border:1px solid var(--line);border-radius:12px;padding:12px 14px;overflow-x:auto;margin:10px 0}
.md pre code{border:0;background:transparent;padding:0;display:block;white-space:pre}
.md blockquote{margin:8px 0;padding:6px 12px;border-inline-start:3px solid var(--accent);color:var(--muted);background:var(--chip);border-radius:8px}
.md hr{border:0;border-top:1px solid var(--line);margin:14px 0}
.md-tablewrap{overflow-x:auto;margin:10px 0}
.md table{width:100%;border-collapse:collapse;font-size:.86rem}
.md th,.md td{border-bottom:1px solid var(--line);padding:7px 8px;text-align:right;vertical-align:top}
.md th{color:var(--muted);font-weight:600;background:var(--chip)}
.md .cite{display:inline-block;font-size:.72em;background:var(--chip);border:1px solid var(--line);border-radius:5px;padding:0 4px;color:var(--muted);vertical-align:super;margin:0 1px}
/* ---- AI Overview card ---- */
.aiov{margin:16px 0 24px;padding:16px 18px;border:1px solid var(--line);border-radius:22px;background:linear-gradient(180deg,rgba(139,94,60,.07),transparent 150px),var(--bg);position:relative;text-align:right}
.aiov.has-sources{display:grid;grid-template-columns:minmax(0,1fr) 250px;gap:18px}
.aiov-main{min-width:0}
.aiov-head{display:flex;align-items:center;gap:8px;font-size:.95rem;font-weight:700;margin-bottom:8px}
.aiov-head .sparkle{color:var(--brand);font-size:1.15rem}
.aiov-badge{font-size:.68rem;border:1px solid var(--line);border-radius:999px;padding:0 8px;color:var(--faint);font-weight:400}
.aiov-loading{padding:4px 0 2px}
.ai-stage{display:flex;align-items:center;gap:8px;color:var(--muted);font-size:.86rem;margin:2px 0 10px}
.ai-dot{width:8px;height:8px;border-radius:50%;background:var(--accent);animation:pulse 1s ease-in-out infinite;flex:none}
@keyframes pulse{0%,100%{transform:scale(.65);opacity:.45}50%{transform:scale(1.2);opacity:1}}
.shimmer{height:12px;border-radius:7px;margin:9px 0;background:linear-gradient(90deg,var(--chip) 25%,var(--line) 37%,var(--chip) 63%);background-size:400% 100%;animation:shimmer 1.35s ease infinite}
.shimmer.w90{width:92%}.shimmer.w75{width:76%}.shimmer.w85{width:86%}.shimmer.w60{width:58%}
@keyframes shimmer{0%{background-position:100% 0}100%{background-position:0 0}}
.aiov-body{font-size:.94rem;line-height:1.95;transition:max-height .2s}
.aiov-body.collapsed{max-height:245px;overflow:hidden;-webkit-mask-image:linear-gradient(180deg,#000 62%,transparent);mask-image:linear-gradient(180deg,#000 62%,transparent)}
.aiov-more{display:block;width:100%;margin-top:12px;background:transparent;border:1px solid var(--line);border-radius:999px;padding:9px;color:var(--ink);cursor:pointer;font-size:.86rem;font-family:inherit}
.aiov-more:hover{background:var(--chip)}
.aiov-actions{display:flex;gap:8px;flex-wrap:wrap;align-items:center;margin-top:12px}
.aiov-actions .chip{font-size:.8rem;padding:5px 12px}
.aiov-side{min-width:0}
.srcpanel{display:flex;flex-direction:column;gap:10px;border:1px solid var(--line);border-radius:18px;padding:10px;background:var(--chip);position:sticky;top:76px}
.srccard{display:block;text-decoration:none;background:var(--bg);border:1px solid var(--line);border-radius:13px;padding:10px 11px;color:inherit;transition:border-color .15s}
.srccard:hover{border-color:var(--accent)}
.srccard .sh{display:flex;align-items:center;gap:7px;font-size:.76rem;color:var(--muted)}
.srccard .sh img{width:18px;height:18px;border-radius:50%;background:var(--chip)}
.srccard b{display:block;font-size:.85rem;color:var(--ink);margin:6px 0 3px;line-height:1.55}
.srccard .sn{font-size:.73rem;color:var(--muted);line-height:1.65;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.srccard .smeta{font-size:.7rem;color:var(--brand);margin-top:5px}
@media(max-width:820px){.aiov.has-sources{grid-template-columns:1fr}.srcpanel{position:static;flex-direction:row;overflow-x:auto}.srccard{min-width:200px}}
/* ---- Site tab cards ---- */
.sitegrid{display:grid;grid-template-columns:repeat(auto-fill,minmax(220px,1fr));gap:12px;margin:16px 0}
.sitecard{display:flex;gap:10px;align-items:flex-start;border:1px solid var(--line);border-radius:16px;padding:12px;text-decoration:none;background:var(--bg)}
.sitecard:hover{border-color:var(--accent)}
.sitecard b{display:block;font-size:.9rem;color:var(--link);margin-bottom:2px}
.sitecard span{font-size:.78rem;color:var(--muted);line-height:1.6}
/* ---- AI Mode page ---- */
.ai-body .wrap{max-width:none;padding:0;margin:0;max-width:100%}
.ai-shell{display:flex;min-height:100vh;width:100%;background:var(--bg)}
.ai-side{width:276px;flex:none;border-inline-end:1px solid var(--line);padding:12px 10px;display:flex;flex-direction:column;gap:3px;position:sticky;top:0;height:100vh;overflow-y:auto;background:var(--bg);z-index:30;transition:transform .2s}
.ai-logo{display:flex;align-items:center;justify-content:space-between;padding:4px 10px 12px}
.ai-logo a{display:flex;align-items:center;gap:8px;color:var(--brand);font-weight:800;font-size:1.4rem;text-decoration:none}
.ai-logo svg{width:26px;height:26px}
.ai-closebtn{display:none;background:transparent;border:1px solid var(--line);border-radius:10px;color:var(--muted);cursor:pointer;padding:4px 9px}
.ai-new{display:flex;gap:9px;align-items:center;padding:9px 13px;border-radius:999px;border:1px solid var(--line);background:var(--bg);color:var(--ink);cursor:pointer;font-size:.9rem;width:100%;text-decoration:none;margin-bottom:5px;font-family:inherit}
.ai-new:hover{background:var(--chip)}
.ai-searchwrap{padding:2px 4px 6px}
.ai-searchwrap input{width:100%;font-family:inherit;border:1px solid var(--line);border-radius:999px;background:var(--chip);color:var(--ink);padding:8px 13px;font-size:.82rem}
.ai-navitem{display:flex;gap:9px;align-items:center;padding:8px 11px;border-radius:999px;color:var(--ink);font-size:.88rem;text-decoration:none;background:transparent;border:0;cursor:pointer;width:100%;text-align:right;font-family:inherit}
.ai-navitem:hover{background:var(--chip)}
.ai-sechead{font-size:.72rem;color:var(--faint);margin:14px 12px 5px;font-weight:600}
.ai-nbrow,.ai-threadrow{display:flex;align-items:center;gap:2px;border-radius:999px}
.ai-nbrow:hover,.ai-threadrow:hover{background:var(--chip)}
.ai-threadrow.cur{background:var(--brand)}
.ai-threadrow.cur .ai-threadlink{color:#fff}
.ai-threadlink,.ai-nblink{flex:1;display:flex;align-items:center;gap:8px;text-decoration:none;color:var(--ink);padding:8px 11px;font-size:.87rem;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;border-radius:999px;min-width:0;background:transparent;border:0;text-align:right;cursor:pointer;font-family:inherit}
.ai-threadlink .tt,.ai-nblink .tt{overflow:hidden;text-overflow:ellipsis}
.ai-rowbtn{background:transparent;border:0;color:var(--faint);cursor:pointer;padding:6px 7px;border-radius:50%;flex:none;opacity:0;font-size:.8rem}
.ai-threadrow:hover .ai-rowbtn,.ai-nbrow:hover .ai-rowbtn{opacity:1}
.ai-rowbtn:hover{color:#d93025}
.ai-sidefoot{margin-top:auto;padding-top:10px;border-top:1px solid var(--line);display:flex;align-items:center;gap:6px;flex-wrap:wrap}
.ai-main{flex:1;display:flex;flex-direction:column;min-width:0;height:100vh;overflow:hidden}
.ai-top{display:flex;align-items:center;gap:10px;padding:8px 22px;border-bottom:1px solid var(--line);min-height:54px;position:sticky;top:0;background:var(--bg);z-index:10}
.ai-top .spacer{flex:1}
.ai-top .hamb{display:none;background:transparent;border:1px solid var(--line);border-radius:10px;color:var(--muted);cursor:pointer;padding:5px 9px;font-size:1rem}
.ai-scroll{flex:1;overflow-y:auto;padding:18px 22px 20px}
.ai-center{max-width:800px;margin:0 auto;width:100%}
.ai-greeting{font-size:2rem;font-weight:600;text-align:center;margin:15vh 0 30px;line-height:1.6;letter-spacing:-.3px}
.ai-greeting small{display:block;font-size:.95rem;color:var(--muted);font-weight:400;margin-top:8px}
.ai-msgs{display:flex;flex-direction:column;gap:20px}
.msg{display:flex;gap:10px;align-items:flex-start}
.msg.user{justify-content:flex-start}
.msg.user .bubble{background:var(--chip);border:1px solid var(--line);border-radius:22px;padding:11px 17px;max-width:80%;font-size:.97rem;line-height:1.95;white-space:pre-wrap;word-break:break-word}
.msg.assistant .bubble{flex:1;min-width:0;max-width:100%}
.msg-avatar{width:30px;height:30px;border-radius:50%;background:linear-gradient(135deg,var(--brand),var(--accent));color:#fff;display:flex;align-items:center;justify-content:center;font-size:.95rem;flex:none;margin-top:4px}
.ai-stages{display:flex;flex-direction:column;gap:5px;margin:2px 0 10px}
.ai-stage{display:flex;gap:8px;align-items:center;font-size:.85rem;color:var(--muted)}
.ai-stage.done{color:var(--faint)}
.ai-stage .ai-dot{width:7px;height:7px}
.ai-stage.done .ai-dot{animation:none;background:var(--faint);opacity:.6}
.ai-sources-strip{display:flex;gap:7px;flex-wrap:wrap;margin:0 0 12px}
.ai-src-chip{display:inline-flex;align-items:center;gap:6px;border:1px solid var(--line);border-radius:999px;padding:4px 11px;font-size:.76rem;color:var(--muted);text-decoration:none;background:var(--bg);max-width:240px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.ai-src-chip:hover{border-color:var(--accent);color:var(--ink)}
.ai-src-chip img{width:15px;height:15px;border-radius:50%}
.ai-answer.md{font-size:.97rem;line-height:2.05}
.ai-typing::after{content:'▍';color:var(--brand);animation:blink 1s steps(2) infinite;margin-inline-start:3px}
@keyframes blink{50%{opacity:0}}
.ai-msg-actions{display:flex;gap:6px;align-items:center;margin-top:10px;flex-wrap:wrap}
.ai-act{background:transparent;border:1px solid var(--line);border-radius:999px;padding:4px 10px;font-size:.76rem;color:var(--muted);cursor:pointer;font-family:inherit;text-decoration:none}
.ai-act:hover{background:var(--chip);color:var(--ink)}
.ai-act.on{background:var(--brand);border-color:var(--brand);color:#fff}
.ai-followups{display:flex;flex-wrap:wrap;gap:7px;margin-top:12px}
.ai-followups button{background:var(--chip);border:1px solid var(--line);border-radius:999px;padding:6px 13px;font-size:.82rem;color:var(--ink);cursor:pointer;font-family:inherit}
.ai-followups button:hover{border-color:var(--accent)}
.ai-footer{padding:6px 22px 14px;background:linear-gradient(180deg,transparent,var(--bg) 22%)}
.ai-composer{background:var(--chip);border:1px solid var(--line);border-radius:26px;padding:10px 12px 8px;box-shadow:0 1px 4px rgba(0,0,0,.06)}
.ai-composer:focus-within{border-color:var(--accent);box-shadow:var(--shadow)}
.ai-composer textarea{width:100%;border:0;background:transparent;color:var(--ink);font-family:inherit;font-size:.97rem;line-height:1.8;resize:none;outline:none;min-height:26px;max-height:160px;padding:0 4px}
.ai-composer-bar{display:flex;align-items:center;gap:8px;margin-top:6px}
.ai-plus{width:34px;height:34px;border-radius:50%;border:1px solid var(--line);background:var(--bg);color:var(--muted);cursor:pointer;font-size:1.1rem;line-height:1;flex:none}
.ai-plus:hover{background:var(--chip);color:var(--ink)}
.ai-send{display:inline-flex;align-items:center;gap:6px;border:0;border-radius:999px;padding:8px 16px;font-size:.85rem;font-weight:600;color:#fff;background:linear-gradient(135deg,#8b5e3c,#c08a57);cursor:pointer;font-family:inherit;flex:none}
.ai-send:hover{filter:brightness(1.08)}
.ai-send:disabled{opacity:.55;cursor:default}
.ai-hint{font-size:.72rem;color:var(--faint);text-align:center;margin-top:8px}
.nbdlg{border:1px solid var(--line);border-radius:18px;padding:20px;max-width:520px;width:calc(100% - 32px);background:var(--bg);color:var(--ink);box-shadow:var(--shadow)}
.nbdlg::backdrop{background:rgba(0,0,0,.45)}
.nbdlg h3{margin:0 0 10px;display:flex;justify-content:space-between;align-items:center;gap:10px}
.nbdlg textarea,.nbdlg input{width:100%;font-family:inherit;border:1px solid var(--line);border-radius:10px;padding:9px 11px;background:var(--bg);color:var(--ink);font-size:.88rem}
.nbnote{border:1px solid var(--line);border-radius:10px;padding:8px 10px;margin:6px 0;font-size:.84rem;line-height:1.8;display:flex;justify-content:space-between;gap:8px;white-space:pre-wrap}
.nbnote button{background:transparent;border:0;color:var(--faint);cursor:pointer;flex:none}
.nbnote button:hover{color:#d93025}
@media(max-width:860px){
  .ai-side{position:fixed;inset-block:0;inset-inline-start:0;transform:translateX(105%);box-shadow:var(--shadow)}
  html[dir=rtl] .ai-side{transform:translateX(105%)}
  .ai-side.open{transform:translateX(0)}
  .ai-closebtn,.ai-top .hamb{display:inline-flex}
  .ai-top{padding:8px 12px}
  .ai-scroll,.ai-footer{padding-inline:12px}
  .ai-greeting{font-size:1.5rem;margin-top:10vh}
}
/* ---- Auth & account ---- */
.auth-wrap{max-width:430px;margin:7vh auto;padding:26px 26px 22px;border:1px solid var(--line);border-radius:24px;box-shadow:var(--shadow);background:var(--bg)}
.auth-wrap .logo{display:flex;align-items:center;gap:8px;color:var(--brand);font-weight:800;font-size:1.35rem;justify-content:center;margin-bottom:10px}
.auth-wrap .logo svg{width:26px;height:26px}
.auth-wrap h1{margin:0 0 4px;font-size:1.3rem;text-align:center}
.auth-wrap .sub{color:var(--muted);font-size:.86rem;margin:0 0 20px;text-align:center}
.field{display:flex;flex-direction:column;gap:5px;margin-bottom:12px;font-size:.83rem;color:var(--muted)}
.field input{font-family:inherit;font-size:.94rem;padding:10px 12px;border:1px solid var(--line);border-radius:10px;background:var(--bg);color:var(--ink)}
.field input:focus{outline:2px solid var(--accent);outline-offset:0;border-color:transparent}
.btn-primary{width:100%;padding:11px;border:0;border-radius:10px;background:var(--brand);color:#fff;font-size:.94rem;cursor:pointer;font-family:inherit}
.btn-primary:hover{filter:brightness(1.08)}
.auth-err{color:#d93025;font-size:.83rem;min-height:20px;margin:4px 0 6px}
.auth-alt{font-size:.84rem;color:var(--muted);text-align:center;margin-top:14px}
.auth-alt a{color:var(--link);text-decoration:none}
.account-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(140px,1fr));gap:10px;margin:16px 0}
.statcard{border:1px solid var(--line);border-radius:16px;padding:14px;text-align:center}
.statcard b{display:block;font-size:1.5rem;color:var(--brand)}
.statcard span{font-size:.78rem;color:var(--muted)}
.profile-card{display:flex;align-items:center;gap:14px;border:1px solid var(--line);border-radius:20px;padding:18px;margin:14px 0}
.profile-card .bigav{width:62px;height:62px;border-radius:50%;display:grid;place-items:center;color:#fff;font-size:1.6rem;font-weight:700;flex:none}
.profile-card h2{margin:0 0 2px;font-size:1.2rem}
.profile-card p{margin:0;color:var(--muted);font-size:.84rem}
.section-card{border:1px solid var(--line);border-radius:20px;padding:18px;margin:16px 0}
.section-card h3{margin:0 0 12px;font-size:1rem}

"#;

const JS: &str = r#"
(function(){
  var tb=document.getElementById('themeBtn');
  if(tb)tb.onclick=function(){var d=document.documentElement.getAttribute('data-theme')==='dark';document.documentElement.setAttribute('data-theme',d?'':'dark');try{localStorage.setItem('begard_theme',d?'':'dark');}catch(e){}};
  var input=document.getElementById('q'),box=document.getElementById('suggest'),form=document.getElementById('searchForm');
  if(!input||!box)return;
  var items=[],active=-1,timer=null,suppress=false;
  var icClock='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>';
  var icSearch='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>';
  function recents(){try{return JSON.parse(localStorage.getItem('begard_recent')||'[]');}catch(e){return[];}}
  function render(list,icon){items=list;active=-1;box.innerHTML='';if(!list.length){box.classList.remove('open');return;}
    list.forEach(function(s){var d=document.createElement('div');d.className='si';d.setAttribute('role','option');
      d.innerHTML=(icon||icSearch)+'<span></span>';d.lastChild.textContent=s;
      d.onmousedown=function(e){e.preventDefault();pick(s);};box.appendChild(d);});
    box.classList.add('open');}
  function paint(){Array.prototype.forEach.call(box.children,function(el,i){el.classList.toggle('active',i===active);});}
  function pick(s){input.value=s;suppress=true;box.classList.remove('open');if(form)form.submit();}
  function fetchSug(){
    if(suppress)return;
    var q=input.value.trim();
    if(q.length<2){var r=recents();render(r.length?r:[],icClock);return;}
    fetch('/api/v1/suggest?q='+encodeURIComponent(q)).then(function(r){return r.json();}).then(function(d){if(!suppress)render(d||[]);}).catch(function(){if(!suppress)render([]);});
  }
  input.addEventListener('input',function(){suppress=false;clearTimeout(timer);timer=setTimeout(fetchSug,150);});
  // Opening on focus makes no sense on initial page load (homepage autofocus
  // would pop the panel open immediately). Open recents only on an explicit
  // click in an empty box; typing always opens suggestions normally.
  input.addEventListener('click',function(){if(!input.value.trim())fetchSug();});
  box.classList.remove('open');
  input.addEventListener('keydown',function(e){
    if(e.key==='ArrowDown'){e.preventDefault();active=Math.min(active+1,items.length-1);paint();}
    else if(e.key==='ArrowUp'){e.preventDefault();active=Math.max(active-1,0);paint();}
    else if(e.key==='Enter'&&active>=0){e.preventDefault();pick(items[active]);}
    else if(e.key==='Escape'){box.classList.remove('open');active=-1;}
  });
  document.addEventListener('click',function(e){if(!box.contains(e.target)&&e.target!==input)box.classList.remove('open');});
  document.addEventListener('keydown',function(e){
    var tag=(e.target&&e.target.tagName)||'';
    if(e.key==='/'&&tag!=='INPUT'&&tag!=='TEXTAREA'){e.preventDefault();input.focus();input.select();}
  });
  if(form)form.addEventListener('submit',function(e){
    var q=input.value.trim();
    suppress=true;active=-1;clearTimeout(timer);box.classList.remove('open');
    if(!q){e.preventDefault();return;}
    try{var r=recents().filter(function(x){return x!==q;});r.unshift(q);localStorage.setItem('begard_recent',JSON.stringify(r.slice(0,10)));}catch(e){}
  });
  document.querySelectorAll('.chip[data-q]').forEach(function(c){c.addEventListener('click',function(){suppress=true;clearTimeout(timer);box.classList.remove('open');input.value=c.getAttribute('data-q');if(form)form.submit();});});
})();

(function(){
  var input=document.getElementById('q');
  var clearBtn=document.getElementById('clearQ');
  function syncClear(){if(clearBtn&&input)clearBtn.hidden=!input.value.trim();}
  if(input&&clearBtn){
    syncClear();
    input.addEventListener('input',syncClear);
    clearBtn.addEventListener('click',function(){input.value='';syncClear();input.focus();});
  }
  var voiceBtn=document.getElementById('voiceBtn');
  var SR=window.SpeechRecognition||window.webkitSpeechRecognition;
  if(voiceBtn&&SR&&input){
    voiceBtn.hidden=false;
    voiceBtn.addEventListener('click',function(){
      try{
        var rec=new SR();rec.lang='fa-IR';rec.interimResults=false;rec.maxAlternatives=1;
        voiceBtn.disabled=true;voiceBtn.textContent='…';
        rec.onresult=function(ev){var t=ev.results[0][0].transcript;input.value=t;if(t)sbmit();};
        rec.onend=function(){voiceBtn.disabled=false;voiceBtn.textContent='🎙';};
        rec.onerror=function(){voiceBtn.disabled=false;voiceBtn.textContent='🎙';};
        rec.start();
      }catch(e){voiceBtn.hidden=true;}
    });
    function sbmit(){var f=document.getElementById('searchForm');if(f)f.submit();}
  }
  var copyBtn=document.getElementById('copyBtn');
  if(copyBtn)copyBtn.addEventListener('click',function(){
    var done=function(){copyBtn.title='کپی شد!';copyBtn.setAttribute('aria-label','کپی شد');setTimeout(function(){copyBtn.title='کپی پیوند جستجو';},1500);};
    if(navigator.clipboard&&navigator.clipboard.writeText){navigator.clipboard.writeText(location.href).then(done);}
    else{var t=document.createElement('textarea');t.value=location.href;document.body.appendChild(t);t.select();try{document.execCommand('copy');done();}catch(e){}document.body.removeChild(t);}
  });
  var shareBtn=document.getElementById('shareBtn');
  if(shareBtn)shareBtn.addEventListener('click',function(){
    var data={title:document.title,url:location.href};
    if(navigator.share){navigator.share(data).catch(function(){});}
    else if(navigator.clipboard&&navigator.clipboard.writeText){navigator.clipboard.writeText(location.href);}
  });
  var printBtn=document.getElementById('printBtn');
  if(printBtn)printBtn.addEventListener('click',function(){window.print();});
  var helpDlg=document.getElementById('helpDlg');
  var helpBtn=document.getElementById('helpBtn');
  function openHelp(){if(helpDlg&&helpDlg.showModal)helpDlg.showModal();}
  if(helpBtn)helpBtn.addEventListener('click',openHelp);
  var helpClose=document.getElementById('helpClose');
  if(helpClose&&helpDlg)helpClose.addEventListener('click',function(){helpDlg.close();});
  document.addEventListener('keydown',function(e){
    var tag=(e.target&&e.target.tagName)||'';
    if(e.key==='?'&&tag!=='INPUT'&&tag!=='TEXTAREA'){e.preventDefault();openHelp();}
  });
  var recent=document.getElementById('recentChips');
  if(recent){
    try{
      var list=JSON.parse(localStorage.getItem('begard_recent')||'[]');
      list.slice(0,8).forEach(function(q){
        var a=document.createElement('a');a.className='chip';a.href='/search?q='+encodeURIComponent(q);a.textContent=q;recent.appendChild(a);
      });
      if(list.length){recent.previousElementSibling&&(recent.style.display='flex');}
    }catch(e){}
  }
  var toolForm=document.getElementById('toolForm');
  if(toolForm){
    toolForm.addEventListener('submit',function(e){
      e.preventDefault();
      var q=(input&&input.value.trim())||'';
      var parts=q?[q]:[];
      [['toolSite','site:'],['toolLang','lang:'],['toolTopic','topic:'],['toolYear','after:']].forEach(function(pair){
        var el=document.getElementById(pair[0]);
        if(el&&el.value.trim()){
          var v=el.value.trim();
          if(pair[0]==='toolYear'&&v.length===4)v=v+'-01-01';
          parts.push(pair[1]+v);
        }
      });
      var qq=parts.join(' ').trim();
      if(qq)location.href='/search?q='+encodeURIComponent(qq);
    });
  }
})();

(function(){
  function escHtml(s){return String(s==null?'':s).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;');}
  function escAttr(s){return escHtml(s).replace(/'/g,'&#39;');}
  function inlineMd(s){
    var out=escHtml(s);
    out=out.replace(/`([^`]+)`/g,'<code>$1</code>');
    out=out.replace(/\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g,function(m,t,u){return '<a href="'+u+'" target="_blank" rel="noopener noreferrer">'+t+'</a>';});
    out=out.replace(/\*\*([^*]+)\*\*/g,'<strong>$1</strong>');
    out=out.replace(/\*([^*\n]+)\*/g,'<em>$1</em>');
    out=out.replace(/\[(\d+)\]/g,'<span class="cite" title="منبع $1">[$1]</span>');
    return out;
  }
  function renderMarkdown(md){
    if(!md)return '';
    var lines=String(md).replace(/\r\n?/g,'\n').split('\n');
    var html='',i=0,inList=false,listType='';
    function closeList(){if(inList){html+='</'+listType+'>';inList=false;listType='';}}
    function cells(l){return l.trim().replace(/^\|/,'').replace(/\|$/,'').split('|').map(function(c){return inlineMd(c.trim());});}
    while(i<lines.length){
      var line=lines[i];
      if(/^```/.test(line)){
        closeList(); var buf=[]; i++;
        while(i<lines.length&&!/^```/.test(lines[i])){buf.push(lines[i]);i++;}
        i++; html+='<pre><code>'+escHtml(buf.join('\n'))+'</code></pre>'; continue;
      }
      if(/^\s*\|.*\|\s*$/.test(line)&&i+1<lines.length&&/^\s*\|[\s:\-|]+\|\s*$/.test(lines[i+1])){
        closeList();
        var head=cells(line); i+=2; var rows=[];
        while(i<lines.length&&/^\s*\|.*\|\s*$/.test(lines[i])){rows.push(cells(lines[i]));i++;}
        html+='<div class="md-tablewrap"><table><thead><tr>'+head.map(function(c){return '<th>'+c+'</th>';}).join('')+'</tr></thead><tbody>';
        rows.forEach(function(r){html+='<tr>'+r.map(function(c){return '<td>'+c+'</td>';}).join('')+'</tr>';});
        html+='</tbody></table></div>'; continue;
      }
      var h=/^(#{1,4})\s+(.*)$/.exec(line);
      if(h){closeList(); var lvl=h[1].length; html+='<h'+lvl+'>'+inlineMd(h[2])+'</h'+lvl+'>'; i++; continue;}
      if(/^\s*([-*+])\s+/.test(line)){
        if(!inList||listType!=='ul'){closeList(); html+='<ul>'; inList=true; listType='ul';}
        html+='<li>'+inlineMd(line.replace(/^\s*[-*+]\s+/,''))+'</li>'; i++; continue;
      }
      if(/^\s*\d+[.)]\s+/.test(line)){
        if(!inList||listType!=='ol'){closeList(); html+='<ol>'; inList=true; listType='ol';}
        html+='<li>'+inlineMd(line.replace(/^\s*\d+[.)]\s+/,''))+'</li>'; i++; continue;
      }
      if(/^\s*>\s?/.test(line)){closeList(); html+='<blockquote>'+inlineMd(line.replace(/^\s*>\s?/,''))+'</blockquote>'; i++; continue;}
      if(/^\s*(---|\*\*\*)\s*$/.test(line)){closeList(); html+='<hr>'; i++; continue;}
      if(!line.trim()){closeList(); i++; continue;}
      closeList();
      var para=[line]; i++;
      while(i<lines.length&&lines[i].trim()&&!/^(#{1,4}\s|```|\s*\||\s*[-*+]\s|\s*\d+[.)]\s|\s*>\s?|---)/.test(lines[i])){para.push(lines[i]);i++;}
      html+='<p>'+inlineMd(para.join(' '))+'</p>';
    }
    closeList();
    return html;
  }
  window.renderMarkdown=renderMarkdown;
  window.escHtml=escHtml;

  // ---------------- AI Overview on results page ----------------
  var ov=document.getElementById('aiOverview');
  if(ov&&window.EventSource){
    var oq=ov.getAttribute('data-q')||'';
    var oBody=document.getElementById('aiovBody');
    var oLoad=document.getElementById('aiovLoading');
    var oStage=document.getElementById('aiovStage');
    var oSide=document.getElementById('aiovSources');
    var oPanel=document.getElementById('srcPanel');
    var oMore=document.getElementById('aiovMore');
    var oActions=document.getElementById('aiovActions');
    var oRaw='',oPending=false,oTimer=null;
    function oPaint(){oPending=false;if(oBody)oBody.innerHTML=renderMarkdown(oRaw);}
    function oQueue(){if(oPending)return;oPending=true;setTimeout(oPaint,70);}
    var oes=new EventSource('/api/v1/ai/stream?mode=overview&q='+encodeURIComponent(oq));
    oes.onmessage=function(ev){
      var d;try{d=JSON.parse(ev.data);}catch(e){return;}
      if(d.type==='status'){if(oStage)oStage.textContent=d.text||'';}
      else if(d.type==='sources'){
        if(oPanel&&d.sources){
          oPanel.innerHTML=d.sources.slice(0,4).map(function(s){
            return '<a class="srccard" href="'+escAttr(s.url)+'" target="_blank" rel="noopener noreferrer">'+
              '<div class="sh"><img src="/favicon/'+encodeURIComponent(s.domain)+'" alt="" loading="lazy" referrerpolicy="no-referrer" onerror="this.remove()"><span>'+escHtml(s.domain)+'</span></div>'+
              '<b>'+escHtml(s.title)+'</b><div class="sn">'+escHtml(s.snippet)+'</div>'+
              (s.topic?'<div class="smeta">✦ '+escHtml(s.topic)+'</div>':'')+'</a>';
          }).join('');
        }
        if(oSide&&d.sources&&d.sources.length){oSide.hidden=false;ov.classList.add('has-sources');}
      }
      else if(d.type==='delta'){if(oLoad)oLoad.hidden=true;oRaw+=d.text||'';oQueue();}
      else if(d.type==='done'){
        oPaint();if(oLoad)oLoad.hidden=true;
        if(oActions)oActions.hidden=false;
        if(oMore){setTimeout(function(){if(oBody&&oBody.scrollHeight>270){oBody.classList.add('collapsed');oMore.hidden=false;}},80);}
        oes.close();
      }
      else if(d.type==='error'){if(oStage)oStage.textContent=d.message||'خطا در پاسخ AI';oes.close();}
    };
    oes.onerror=function(){if(oLoad)oLoad.hidden=true;if(oStage&&!oRaw)oStage.textContent='پاسخ AI در دسترس نیست.';oes.close();};
    if(oMore)oMore.addEventListener('click',function(){
      var col=oBody.classList.toggle('collapsed');
      oMore.textContent=col?'نمایش بیشتر ▾':'نمایش کمتر ▴';
    });
    var oCopy=document.getElementById('aiovCopy');
    if(oCopy)oCopy.addEventListener('click',function(){
      if(navigator.clipboard&&navigator.clipboard.writeText){navigator.clipboard.writeText(oRaw);oCopy.textContent='کپی شد ✓';setTimeout(function(){oCopy.textContent='کپی پاسخ';},1400);}
    });
  }

  // ---------------- AI Mode chat page ----------------
  var page=document.getElementById('aiPage');
  if(page){
    var boot=window.__AI_BOOT__||{};
    var msgsEl=document.getElementById('aiMessages');
    var greet=document.getElementById('aiGreeting');
    var inputEl=document.getElementById('aiInput');
    var sendBtn=document.getElementById('aiSend');
    var scrollEl=document.getElementById('aiScroll');
    var sideEl=document.getElementById('aiSide');
    var threadListEl=document.getElementById('aiThreadList');
    var nbListEl=document.getElementById('aiNotebooks');
    var activeThread=boot.threadId||null;
    var streaming=false,activeEs=null;
    var notebooks=boot.notebooks||[];
    var activeNb=null;
    var nbNewDlg=document.getElementById('nbNewDlg');
    var nbViewDlg=document.getElementById('nbViewDlg');

    function closeSide(){if(sideEl)sideEl.classList.remove('open');}
    function scrollBottom(){if(scrollEl)scrollEl.scrollTop=scrollEl.scrollHeight;}
    function updateGreeting(){
      if(!greet||!msgsEl)return;
      greet.style.display=msgsEl.children.length?'none':'block';
    }
    function resizeInput(){if(!inputEl)return;inputEl.style.height='auto';inputEl.style.height=Math.min(inputEl.scrollHeight,160)+'px';}
    function sourcesStrip(sources,hidden){
      var html=(sources||[]).map(function(s){
        return '<a class="ai-src-chip" href="'+escAttr(s.url)+'" target="_blank" rel="noopener noreferrer" title="'+escAttr(s.title)+'"><img src="/favicon/'+encodeURIComponent(s.domain)+'" alt="" loading="lazy" referrerpolicy="no-referrer" onerror="this.remove()"><span>'+escHtml(s.title||s.domain)+'</span></a>';
      }).join('');
      return '<div class="ai-sources-strip"'+(hidden&&!html?' hidden':'')+'>'+html+'</div>';
    }
    function actionButtons(mid){
      var midAttr=mid?(' data-mid="'+mid+'"'):'';
      return '<button type="button" class="ai-act" data-copy-msg="1">کپی</button>'+
        '<button type="button" class="ai-act" data-fb="1"'+midAttr+'>👍 مفید بود</button>'+
        '<button type="button" class="ai-act" data-fb="-1"'+midAttr+'>👎 مفید نبود</button>'+
        '<a class="ai-act" href="/search?q='+encodeURIComponent(boot.lastQuery||'')+'" data-search-msg="1">جستجوی وب</a>';
    }
    function bindMessageActions(root,text,mid){
      root.querySelectorAll('[data-copy-msg]').forEach(function(b){b.onclick=function(){
        if(navigator.clipboard&&navigator.clipboard.writeText){navigator.clipboard.writeText(text);b.textContent='کپی شد ✓';setTimeout(function(){b.textContent='کپی';},1400);}
      };});
      root.querySelectorAll('[data-search-msg]').forEach(function(a){
        // updated dynamically from the last user question
        a.href='/search?q='+encodeURIComponent((boot.lastQuery||''));
      });
      root.querySelectorAll('[data-fb]').forEach(function(b){
        b.onclick=function(){
          var val=parseInt(b.getAttribute('data-fb'),10)||0;
          var midv=b.getAttribute('data-mid');
          if(!midv)return;
          root.querySelectorAll('[data-fb]').forEach(function(x){x.classList.remove('on');});
          b.classList.add('on');
          fetch('/api/v1/ai/feedback',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({message_id:parseInt(midv,10),value:val})}).catch(function(){});
        };
      });
    }
    function addUserMessage(text){
      var el=document.createElement('div');
      el.className='msg user';
      el.innerHTML='<div class="bubble">'+escHtml(text)+'</div>';
      msgsEl.appendChild(el);
      updateGreeting();
      scrollBottom();
    }
    function appendAssistantShell(){
      var el=document.createElement('div');
      el.className='msg assistant';
      el.innerHTML='<div class="msg-avatar">✦</div><div class="bubble">'+
        '<div class="ai-stages"></div>'+
        '<div class="ai-sources-strip" hidden></div>'+
        '<div class="ai-answer md ai-typing"></div>'+
        '<div class="ai-msg-actions" hidden></div>'+
        '<div class="ai-followups" hidden></div>'+
        '</div>';
      msgsEl.appendChild(el);
      updateGreeting();
      scrollBottom();
      return {
        el:el,
        stages:el.querySelector('.ai-stages'),
        sources:el.querySelector('.ai-sources-strip'),
        answer:el.querySelector('.ai-answer'),
        actions:el.querySelector('.ai-msg-actions'),
        followups:el.querySelector('.ai-followups'),
        raw:'',pending:false,timer:null,curStage:null
      };
    }
    function renderStoredMessage(m){
      if(m.role==='user'){addUserMessage(m.content);return;}
      var el=document.createElement('div');
      el.className='msg assistant';
      el.innerHTML='<div class="msg-avatar">✦</div><div class="bubble">'+
        sourcesStrip(m.sources||[],true)+
        '<div class="ai-answer md">'+renderMarkdown(m.content)+'</div>'+
        '<div class="ai-msg-actions">'+actionButtons(m.id)+'</div>'+
        '<div class="ai-followups" hidden></div></div>';
      msgsEl.appendChild(el);
      bindMessageActions(el,m.content,m.id);
      updateGreeting();
    }
    function loadThread(id,skipUrl){
      if(!id)return;
      fetch('/api/v1/ai/threads/'+id).then(function(r){return r.ok?r.json():null;}).then(function(d){
        if(!d||!d.thread)return;
        activeThread=id;
        if(msgsEl)msgsEl.innerHTML='';
        (d.messages||[]).forEach(renderStoredMessage);
        updateGreeting();
        highlightThread();
        if(!skipUrl){try{history.replaceState(null,'','/ai?thread='+encodeURIComponent(id));}catch(e){}}
        closeSide();
        scrollBottom();
      }).catch(function(){});
    }
    function newThread(){
      if(activeEs){activeEs.close();activeEs=null;}
      streaming=false;if(sendBtn)sendBtn.disabled=false;
      activeThread=null;
      if(msgsEl)msgsEl.innerHTML='';
      updateGreeting();
      highlightThread();
      try{history.replaceState(null,'','/ai');}catch(e){}
      if(inputEl)inputEl.focus();
      closeSide();
    }
    function highlightThread(){
      if(!threadListEl)return;
      threadListEl.querySelectorAll('.ai-threadrow').forEach(function(row){
        var link=row.querySelector('.ai-threadlink');
        var id=link?parseInt(link.getAttribute('data-id'),10):0;
        if(id===activeThread)row.classList.add('cur');else row.classList.remove('cur');
      });
    }
    function threadRowHtml(t){
      return '<div class="ai-threadrow'+(t.id===activeThread?' cur':'')+'" data-title="'+escAttr((t.title||'').toLowerCase())+'">'+
        '<button type="button" class="ai-threadlink" data-id="'+t.id+'"><span class="tt">'+escHtml(t.title||'گفتگوی بدون عنوان')+'</span></button>'+
        '<button type="button" class="ai-rowbtn" data-del-thread="'+t.id+'" title="حذف گفتگو" aria-label="حذف گفتگو">✕</button></div>';
    }
    function refreshThreads(){
      if(!threadListEl)return;
      fetch('/api/v1/ai/threads').then(function(r){return r.json();}).then(function(d){
        var list=d.threads||[];
        if(!list.length){threadListEl.innerHTML='<div style="font-size:.78rem;color:var(--faint);padding:6px 12px">هنوز گفتگویی ندارید.</div>';return;}
        threadListEl.innerHTML=list.map(threadRowHtml).join('');
        filterThreads();
      }).catch(function(){});
    }
    function filterThreads(){
      if(!threadListEl)return;
      var qEl=document.getElementById('aiSearchThreads');
      var q=qEl?qEl.value.trim().toLowerCase():'';
      threadListEl.querySelectorAll('.ai-threadrow').forEach(function(row){
        var t=row.getAttribute('data-title')||'';
        row.style.display=(!q||t.indexOf(q)>=0)?'':'none';
      });
    }
    function refreshNotebooks(){
      fetch('/api/v1/notebooks').then(function(r){return r.json();}).then(function(d){
        notebooks=d.notebooks||[];renderNotebooks();
      }).catch(function(){});
    }
    function renderNotebooks(){
      if(!nbListEl)return;
      if(!notebooks.length){nbListEl.innerHTML='<div style="font-size:.78rem;color:var(--faint);padding:6px 12px">دفترچه‌ای ندارید.</div>';return;}
      nbListEl.innerHTML=notebooks.map(function(n){
        return '<div class="ai-nbrow"><button type="button" class="ai-nblink" data-nb="'+n.id+'">📓 <span class="tt">'+escHtml(n.title)+'</span></button></div>';
      }).join('');
    }
    function openNotebook(id){
      var nb=notebooks.filter(function(n){return n.id===id;})[0];
      if(!nb||!nbViewDlg)return;
      activeNb=nb;
      var title=document.getElementById('nbViewTitle');
      if(title)title.textContent=nb.title;
      renderNotes(nb);
      if(nbViewDlg.showModal)nbViewDlg.showModal();
    }
    function renderNotes(nb){
      var box=document.getElementById('nbNotes');
      if(!box)return;
      var notes=nb.notes||[];
      if(!notes.length){box.innerHTML='<div style="font-size:.82rem;color:var(--faint);padding:8px 2px">هنوز یادداشتی نیست.</div>';return;}
      box.innerHTML=notes.map(function(n){
        return '<div class="nbnote"><span>'+escHtml(n.content)+'</span><button type="button" data-del-note="'+n.id+'" title="حذف یادداشت">✕</button></div>';
      }).join('');
      box.querySelectorAll('[data-del-note]').forEach(function(b){
        b.onclick=function(){
          if(!activeNb)return;
          fetch('/api/v1/notebooks/'+activeNb.id+'/notes/'+b.getAttribute('data-del-note'),{method:'DELETE'}).then(function(){
            refreshNotebooks();setTimeout(function(){
              var nb=notebooks.filter(function(n){return n.id===activeNb.id;})[0];
              if(nb){renderNotes(nb);}else if(nbViewDlg){nbViewDlg.close();}
            },120);
          });
        };
      });
    }
    function submit(text){
      if(streaming)return;
      text=(text||'').trim();
      if(!text||!msgsEl)return;
      boot.lastQuery=text;
      if(inputEl){inputEl.value='';resizeInput();}
      addUserMessage(text);
      var shell=appendAssistantShell();
      streaming=true;
      if(sendBtn)sendBtn.disabled=true;
      var stageCount=0;
      var esUrl='/api/v1/ai/stream?mode=chat&q='+encodeURIComponent(text)+(activeThread?('&thread='+encodeURIComponent(activeThread)):'');
      var es=new EventSource(esUrl);
      activeEs=es;
      function paint(){
        shell.pending=false;
        shell.answer.innerHTML=renderMarkdown(shell.raw);
        scrollBottom();
      }
      function queuePaint(){
        if(shell.pending)return;
        shell.pending=true;
        setTimeout(paint,70);
      }
      es.onmessage=function(ev){
        var d;try{d=JSON.parse(ev.data);}catch(e){return;}
        if(d.type==='status'){
          if(shell.curStage)shell.curStage.classList.add('done');
          var st=document.createElement('div');
          st.className='ai-stage';
          st.innerHTML='<span class="ai-dot"></span><span>'+escHtml(d.text||'')+'</span>';
          shell.stages.appendChild(st);
          shell.curStage=st;stageCount++;
          scrollBottom();
        } else if(d.type==='sources'){
          if(d.sources&&d.sources.length){shell.sources.innerHTML=sourcesStrip(d.sources,false);shell.sources.removeAttribute('hidden');}
        } else if(d.type==='delta'){
          shell.raw+=(d.text||'');
          queuePaint();
        } else if(d.type==='done'){
          paint();
          shell.answer.classList.remove('ai-typing');
          if(shell.curStage)shell.curStage.classList.add('done');
          if(stageCount){shell.stages.style.display='none';}
          if(d.thread_id){activeThread=d.thread_id;try{history.replaceState(null,'','/ai?thread='+encodeURIComponent(d.thread_id));}catch(e){}}
          shell.actions.innerHTML=actionButtons(d.message_id);
          shell.actions.removeAttribute('hidden');
          bindMessageActions(shell.el,shell.raw,d.message_id);
          var actSearch=shell.actions.querySelector('[data-search-msg]');
          if(actSearch)actSearch.href='/search?q='+encodeURIComponent(text);
          if(d.followups&&d.followups.length){
            shell.followups.innerHTML=d.followups.map(function(f){
              return '<button type="button">'+escHtml(f)+'</button>';
            }).join('');
            shell.followups.removeAttribute('hidden');
            shell.followups.querySelectorAll('button').forEach(function(b){
              b.onclick=function(){submit(b.textContent);};
            });
          }
          streaming=false;activeEs=null;
          if(sendBtn)sendBtn.disabled=false;
          es.close();
          refreshThreads();
          scrollBottom();
        } else if(d.type==='error'){
          if(shell.curStage)shell.curStage.classList.add('done');
          shell.answer.classList.remove('ai-typing');
          if(!shell.raw)shell.answer.innerHTML='<p>'+escHtml(d.message||'خطا در پاسخ‌گویی.')+'</p>';
          streaming=false;activeEs=null;
          if(sendBtn)sendBtn.disabled=false;
          es.close();
        }
      };
      es.onerror=function(){
        if(!streaming){es.close();return;}
        if(shell.curStage)shell.curStage.classList.add('done');
        shell.answer.classList.remove('ai-typing');
        if(!shell.raw){shell.answer.innerHTML='<p>ارتباط با عامل AI قطع شد. دوباره تلاش کنید.</p>';}
        streaming=false;activeEs=null;
        if(sendBtn)sendBtn.disabled=false;
        es.close();
      };
    }
    window.__aiSubmit=submit;
    if(sendBtn)sendBtn.addEventListener('click',function(){if(inputEl)submit(inputEl.value);});
    if(inputEl){
      inputEl.addEventListener('input',resizeInput);
      inputEl.addEventListener('keydown',function(e){
        if(e.key==='Enter'&&!e.shiftKey){e.preventDefault();submit(inputEl.value);}
      });
      resizeInput();
    }
    var plusBtn=document.getElementById('aiPlus');
    if(plusBtn)plusBtn.addEventListener('click',function(){if(inputEl)inputEl.focus();});
    var newBtn=document.getElementById('aiNew');
    if(newBtn)newBtn.addEventListener('click',newThread);
    var sideToggle=document.getElementById('aiSideToggle');
    if(sideToggle)sideToggle.addEventListener('click',function(){if(sideEl)sideEl.classList.add('open');});
    var sideClose=document.getElementById('aiSideClose');
    if(sideClose)sideClose.addEventListener('click',closeSide);
    var searchThreads=document.getElementById('aiSearchThreads');
    if(searchThreads)searchThreads.addEventListener('input',filterThreads);
    if(threadListEl)threadListEl.addEventListener('click',function(e){
      var del=e.target.closest('[data-del-thread]');
      if(del){
        e.preventDefault();
        var id=parseInt(del.getAttribute('data-del-thread'),10);
        fetch('/api/v1/ai/threads/'+id,{method:'DELETE'}).then(function(){
          if(activeThread===id)newThread();
          refreshThreads();
        });
        return;
      }
      var link=e.target.closest('.ai-threadlink');
      if(link){
        e.preventDefault();
        loadThread(parseInt(link.getAttribute('data-id'),10),false);
      }
    });
    if(nbListEl)nbListEl.addEventListener('click',function(e){
      var link=e.target.closest('.ai-nblink');
      if(link)openNotebook(parseInt(link.getAttribute('data-nb'),10));
    });
    var addNb=document.getElementById('aiAddNotebook');
    if(addNb&&nbNewDlg)addNb.addEventListener('click',function(){if(nbNewDlg.showModal)nbNewDlg.showModal();});
    var nbNewCancel=document.getElementById('nbNewCancel');
    if(nbNewCancel&&nbNewDlg)nbNewCancel.addEventListener('click',function(){nbNewDlg.close();});
    var nbNewSave=document.getElementById('nbNewSave');
    if(nbNewSave&&nbNewDlg)nbNewSave.addEventListener('click',function(){
      var tEl=document.getElementById('nbNewTitle');
      var title=tEl?tEl.value.trim():'';
      if(!title)return;
      fetch('/api/v1/notebooks',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({title:title})}).then(function(r){return r.json();}).then(function(d){
        if(d.ok){if(tEl)tEl.value='';nbNewDlg.close();refreshNotebooks();}
      }).catch(function(){});
    });
    var nbViewClose=document.getElementById('nbViewClose');
    if(nbViewClose&&nbViewDlg)nbViewClose.addEventListener('click',function(){nbViewDlg.close();});
    var nbAddNote=document.getElementById('nbAddNote');
    if(nbAddNote&&nbViewDlg)nbAddNote.addEventListener('click',function(){
      if(!activeNb)return;
      var inp=document.getElementById('nbNoteInput');
      var c=inp?inp.value.trim():'';
      if(!c)return;
      fetch('/api/v1/notebooks/'+activeNb.id+'/notes',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({content:c})}).then(function(){
        if(inp)inp.value='';
        refreshNotebooks();
        setTimeout(function(){
          var nb=notebooks.filter(function(n){return n.id===activeNb.id;})[0];
          if(nb){activeNb=nb;renderNotes(nb);}
        },120);
      }).catch(function(){});
    });
    var nbDelete=document.getElementById('nbDelete');
    if(nbDelete&&nbViewDlg)nbDelete.addEventListener('click',function(){
      if(!activeNb)return;
      var id=activeNb.id;
      fetch('/api/v1/notebooks/'+id,{method:'DELETE'}).then(function(){
        nbViewDlg.close();activeNb=null;refreshNotebooks();
      }).catch(function(){});
    });
    updateGreeting();
    if(boot.threadId){loadThread(boot.threadId,true);}
    if(boot.initialQ){setTimeout(function(){submit(boot.initialQ);},120);}
  }

(function(){
  var form=document.getElementById('authForm');
  if(form){
    var mode=form.getAttribute('data-mode')||'login';
    var err=document.getElementById('authErr');
    form.addEventListener('submit',function(e){
      e.preventDefault();
      if(err)err.textContent='';
      var fd=new FormData(form);
      var body={};
      fd.forEach(function(v,k){body[k]=String(v);});
      var btn=form.querySelector('button[type=submit]');
      if(btn)btn.disabled=true;
      fetch(mode==='signup'?'/api/v1/auth/signup':'/api/v1/auth/login',{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)
      }).then(function(r){return r.json().then(function(d){return {ok:r.ok,d:d};});}).then(function(res){
        if(btn)btn.disabled=false;
        if(res.ok&&res.d&&res.d.ok){
          var next=new URLSearchParams(location.search).get('next');
          location.href=next&&next.charAt(0)==='/'?next:'/account';
        } else if(err){
          err.textContent=(res.d&&res.d.error)||'خطا در ارتباط با سرور';
        }
      }).catch(function(){if(btn)btn.disabled=false;if(err)err.textContent='خطا در ارتباط با سرور';});
    });
  }
  var pform=document.getElementById('profileForm');
  if(pform){
    pform.addEventListener('submit',function(e){
      e.preventDefault();
      var msg=document.getElementById('profileMsg');
      var body={};
      new FormData(pform).forEach(function(v,k){body[k]=String(v);});
      fetch('/api/v1/auth/profile',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)})
      .then(function(r){return r.json();}).then(function(d){
        if(msg)msg.textContent=d.ok?'ذخیره شد ✓':(d.error||'خطا');
      }).catch(function(){if(msg)msg.textContent='خطا';});
    });
  }
  var logoutBtn=document.getElementById('logoutBtn');
  if(logoutBtn){
    logoutBtn.addEventListener('click',function(){
      fetch('/api/v1/auth/logout',{method:'POST'}).then(function(){location.href='/';});
    });
  }
})();
})();
"#;

fn fa_num(n: usize) -> String {
    n.to_string()
        .chars()
        .map(|c| match c {
            '0'..='9' => char::from_u32(0x06F0 + (c as u32 - '0' as u32)).unwrap_or(c),
            _ => c,
        })
        .collect()
}

const SVG_SEARCH: &str = "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\"><circle cx=\"11\" cy=\"11\" r=\"7\"/><path d=\"m20 20-3.5-3.5\"/></svg>";
const SVG_MOON: &str = "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M21 12.8A9 9 0 1 1 11.2 3 7 7 0 0 0 21 12.8Z\"/></svg>";
const SVG_CHEV: &str = "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"m14 6-6 6 6 6\"/></svg>";

const HELP_DIALOG: &str = r#"<dialog class="helpdlg" id="helpDlg" aria-label="راهنمای جستجو">
<h3>راهنمای جستجو و عملگرها <button type="button" class="close" id="helpClose">بستن</button></h3>
<table>
<tr><td><code>site:digiato.com</code></td><td>محدود کردن نتایج به یک دامنه (زیردامنه‌ها هم شامل می‌شوند)</td></tr>
<tr><td><code>-site:example.com</code></td><td>حذف یک دامنه از نتایج</td></tr>
<tr><td><code>"عبارت دقیق"</code></td><td>جستجوی عبارت دقیق</td></tr>
<tr><td><code>-کلمه</code></td><td>حذف یک کلمه از نتایج</td></tr>
<tr><td><code>intitle:کلمه</code></td><td>جستجو فقط در عنوان صفحه</td></tr>
<tr><td><code>inurl:path</code></td><td>جستجو در نشانی صفحه</td></tr>
<tr><td><code>topic:فناوری</code></td><td>فیلتر بر اساس موضوع سایت (فناوری، آموزش، سلامت، سفر…)</td></tr>
<tr><td><code>lang:fa</code> / <code>lang:en</code></td><td>فیلتر زبان صفحه</td></tr>
<tr><td><code>after:2025-01-01</code> / <code>before:2026-01-01</code></td><td>فیلتر تاریخ انتشار</td></tr>
<tr><td><code>filetype:pdf</code></td><td>فیلتر نوع فایل</td></tr>
</table>
<p style="font-size:.82rem;color:var(--muted);margin:12px 0 0">میانبرها: <code>/</code> فوکوس روی جستجو · <code>?</code> همین راهنما · <code>Esc</code> بستن · جهت‌های بالا/پایین برای پیشنهادها</p>
</dialog>"#;

fn page(title: &str, body: &str) -> String {
    page_class(title, body, "")
}

fn page_class(title: &str, body: &str, body_class: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"fa\" dir=\"rtl\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<link rel=\"icon\" type=\"image/svg+xml\" href=\"/favicon.svg\">\
<link rel=\"search\" type=\"application/opensearchdescription+xml\" title=\"بگرد\" href=\"/opensearch.xml\">\
<title>{}</title>\
<script>try{{if(localStorage.getItem('begard_theme')==='dark')document.documentElement.setAttribute('data-theme','dark');}}catch(e){{}}</script>\
<style>{}</style></head><body class=\"{cls}\"><a class=\"skip\" href=\"#main\">پرش به محتوای اصلی</a><div class=\"wrap\" id=\"main\">{}</div>{help}\
<script>{}</script></body></html>",
        html_escape(title),
        CSS,
        body,
        JS,
        help = HELP_DIALOG,
        cls = html_escape(body_class),
    )
}

fn theme_btn() -> String {
    format!("<button class=\"iconbtn\" id=\"themeBtn\" type=\"button\" aria-label=\"حالت تیره/روشن\" title=\"تیره / روشن\">{SVG_MOON}</button>")
}

fn search_form(q: &str, autofocus: bool) -> String {
    // Homepage must not autofocus: the old page auto-opened the suggestions
    // panel on load. Results pages keep autofocus for quick re-querying.
    let focus = if autofocus { " autofocus" } else { "" };
    format!(
        "<div class=\"searchbox\"><form class=\"search\" id=\"searchForm\" action=\"/search\" method=\"get\" role=\"search\">\
<input id=\"q\" name=\"q\" value=\"{}\" placeholder=\"جست‌وجو در وب فارسی…\" autocomplete=\"off\" aria-label=\"بگرد\"{focus}>\
<button class=\"clearq\" id=\"clearQ\" type=\"button\" aria-label=\"پاک کردن جستجو\" title=\"پاک کردن\" hidden>✕</button>\
<button class=\"aimode-pill\" type=\"submit\" formaction=\"/ai\" formmethod=\"get\" aria-label=\"AI Mode\" title=\"گفتگوی هوشمند AI Mode\"><span>✦</span> AI Mode</button>\
<button class=\"voice\" id=\"voiceBtn\" type=\"button\" aria-label=\"جستجوی صوتی\" title=\"جستجوی صوتی\" hidden>🎙</button>\
<button class=\"go\" type=\"submit\" aria-label=\"جستجو\">{SVG_SEARCH}</button></form>\
<div class=\"suggest\" id=\"suggest\" role=\"listbox\"></div></div>",
        html_escape(q)
    )
}

/// Escape a title while wrapping words whose tokens match the query terms.
fn highlight_title(title: &str, terms: &[String]) -> String {
    if terms.is_empty() {
        return html_escape(title);
    }
    let set: std::collections::HashSet<&String> = terms.iter().collect();
    let mut out = String::new();
    for (i, word) in title.split_whitespace().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let hit = tokenize(word).iter().any(|t| set.contains(t));
        if hit {
            out.push_str("<mark>");
            out.push_str(&html_escape(word));
            out.push_str("</mark>");
        } else {
            out.push_str(&html_escape(word));
        }
    }
    out
}

/// Breadcrumb from a URL: domain › segment › segment (truncated).
fn breadcrumb(url: &str, domain: &str) -> String {
    let after = url.split("://").nth(1).unwrap_or(url);
    let path = after.split('/').skip(1).filter(|s| !s.is_empty()).take(3).collect::<Vec<_>>().join(" › ");
    let path = path.split('?').next().unwrap_or("");
    if path.is_empty() {
        html_escape(domain)
    } else {
        format!("{} › {}", html_escape(domain), html_escape(path))
    }
}

const SVG_FAVICON: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 32 32\"><circle cx=\"14\" cy=\"14\" r=\"9\" fill=\"none\" stroke=\"#8b5e3c\" stroke-width=\"4\"/><path d=\"M21 21l7 7\" stroke=\"#d4a373\" stroke-width=\"4\" stroke-linecap=\"round\"/></svg>";

fn icon_client() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        crate::fetch::secure_client_builder()
            .timeout(std::time::Duration::from_secs(5))
            .connect_timeout(std::time::Duration::from_secs(2))
            .redirect(crate::fetch::safe_redirect_policy(4))
            .user_agent("Mozilla/5.0 (compatible; BegardBot/2.0)")
            .build()
            .expect("secure icon client")
    })
}

fn valid_domain(d: &str) -> bool {
    if d.is_empty() || d.len() > 253 || !d.contains('.') {
        return false;
    }
    let tld = d.rsplit('.').next().unwrap_or("");
    if tld.len() < 2 || !tld.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    d.split('.').all(|l| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

fn looks_like_icon(bytes: &[u8], content_type: &str) -> bool {
    if bytes.is_empty() || bytes.len() > 1_000_000 {
        return false;
    }
    let ct = content_type.to_ascii_lowercase();
    if ct.starts_with("image/") {
        if ct.contains("svg") {
            return true;
        }
        return bytes[0] != b'<';
    }
    if ct.contains("text/html") || ct.contains("application/json") {
        return false;
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(64)]).to_ascii_lowercase();
    !head.contains("<!doctype html") && !head.contains("<html") && bytes[0] != b'<'
}

/// Pull the first `<link rel="...icon..." href="...">` URL out of HTML.
fn extract_icon_href(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("<link") {
        let start = from + rel;
        let end = lower[start..].find('>').map(|i| start + i).unwrap_or(lower.len());
        let tag = &html[start..end.min(html.len())];
        let tag_l = &lower[start..end.min(lower.len())];
        if tag_l.contains("icon") {
            if let Some(hpos) = tag_l.find("href=") {
                let after = &tag[hpos + 5..];
                let (quote, _) = after.chars().next().map(|c| (c, c)).unwrap_or(('"', '"'));
                if quote == '"' || quote == '\'' {
                    let rest = &after[1..];
                    if let Some(qend) = rest.find(quote) {
                        let href = rest[..qend].trim().replace("&amp;", "&");
                        if !href.is_empty() && !href.starts_with("data:") {
                            return Some(href);
                        }
                    }
                }
            }
        }
        from = end.saturating_add(1);
        if from >= lower.len() {
            break;
        }
    }
    None
}

fn resolve_icon_url(host: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if href.starts_with("http://") || href.starts_with("https://") {
        Some(href.to_string())
    } else if let Some(rest) = href.strip_prefix("//") {
        Some(format!("https:{rest}"))
    } else if href.starts_with('/') {
        Some(format!("https://{host}{href}"))
    } else {
        Some(format!("https://{host}/{href}"))
    }
}

async fn fetch_icon_at(client: &reqwest::Client, url: &str) -> Option<(Vec<u8>, String)> {
    // Icon URLs come from untrusted page HTML (<link rel="icon">), so the
    // initial URL must pass the same public-host policy as redirect hops.
    if !crate::fetch::is_allowed_public_url_str(url) {
        return None;
    }
    let resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = resp.bytes().await.ok()?.to_vec();
    if looks_like_icon(&bytes, &ct) {
        Some((bytes, ct))
    } else {
        None
    }
}

async fn fetch_site_icon(client: &reqwest::Client, domain: &str) -> Option<(Vec<u8>, String)> {
    let mut hosts = vec![domain.to_string()];
    if !domain.starts_with("www.") {
        hosts.push(format!("www.{domain}"));
    }
    for host in &hosts {
        let ico = format!("https://{host}/favicon.ico");
        if let Some(v) = fetch_icon_at(client, &ico).await {
            return Some(v);
        }
        // Fallback: parse <link rel="icon"> from the homepage.
        if let Ok(resp) = client.get(format!("https://{host}/")).send().await {
            if resp.status().is_success() {
                let html = resp.text().await.unwrap_or_default();
                let html = if html.len() > 300_000 {
                    let mut cut = 300_000;
                    while cut > 0 && !html.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    &html[..cut]
                } else {
                    &html
                };
                if let Some(href) = extract_icon_href(html) {
                    if let Some(url) = resolve_icon_url(host, &href) {
                        if let Some(v) = fetch_icon_at(client, &url).await {
                            return Some(v);
                        }
                    }
                }
            }
        }
        let http_ico = format!("http://{host}/favicon.ico");
        if let Some(v) = fetch_icon_at(client, &http_ico).await {
            return Some(v);
        }
    }
    // No third-party (Google) favicon resolver: the server renders a local
    // letter fallback when a site has no reachable icon.
    None
}

/// Deterministic local SVG letter icon used when a site favicon cannot be
/// fetched. Returning 200 SVG avoids browser 404 console noise and keeps all
/// favicon traffic on our own origin.
fn fallback_icon_svg(domain: &str) -> (Vec<u8>, String) {
    const COLORS: [&str; 8] = [
        "#5b5bd6", "#0f766e", "#b45309", "#be123c",
        "#7c3aed", "#0369a1", "#4d7c0f", "#c2410c",
    ];
    let clean = domain.trim().trim_start_matches("www.");
    let letter = clean
        .chars()
        .find(|c| c.is_ascii_alphanumeric())
        .unwrap_or('?')
        .to_ascii_uppercase();
    let hash = clean
        .bytes()
        .fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    let color = COLORS[hash % COLORS.len()];
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 32 32\">\
         <circle cx=\"16\" cy=\"16\" r=\"16\" fill=\"{color}\"/>\
         <text x=\"16\" y=\"21.5\" text-anchor=\"middle\" font-family=\"system-ui,-apple-system,Segoe UI,sans-serif\" \
         font-size=\"16\" font-weight=\"700\" fill=\"#fff\">{}</text></svg>",
        html_escape(&letter.to_string())
    );
    (svg.into_bytes(), "image/svg+xml".to_string())
}

fn icon_response(bytes: Vec<u8>, mime: String, max_age: u32) -> axum::response::Response {
    let mime = if mime.to_ascii_lowercase().starts_with("image/") {
        mime
    } else {
        "image/x-icon".to_string()
    };
    let ct = HeaderValue::from_str(&mime)
        .unwrap_or_else(|_| HeaderValue::from_static("image/x-icon"));
    let cache = HeaderValue::from_str(&format!("public, max-age={max_age}"))
        .unwrap_or_else(|_| HeaderValue::from_static("public, max-age=3600"));
    (
        [
            (header::CONTENT_TYPE, ct),
            (header::CACHE_CONTROL, cache),
        ],
        bytes,
    )
        .into_response()
}

/// Real site icon proxy with in-memory caching + letter fallback in the UI.
async fn domain_favicon(
    State(state): State<Arc<AppState>>,
    Path(domain): Path<String>,
) -> axum::response::Response {
    let domain = domain.trim().trim_start_matches('.').to_lowercase();
    if !valid_domain(&domain) || crate::fetch::is_blocked_host(&domain) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if let Some((bytes, mime)) = state.favicons.read().await.get(&domain).cloned() {
        return icon_response(bytes, mime, 86400);
    }
    let client = icon_client();
    let (bytes, mime) = fetch_site_icon(client, &domain)
        .await
        .unwrap_or_else(|| fallback_icon_svg(&domain));
    state
        .favicons
        .write()
        .await
        .insert(domain, (bytes.clone(), mime.clone()));
    icon_response(bytes, mime, 86400)
}

async fn favicon_svg() -> axum::response::Response {
    use axum::response::IntoResponse;
    (
        [(axum::http::header::CONTENT_TYPE, "image/svg+xml")],
        SVG_FAVICON,
    )
        .into_response()
}

async fn opensearch(headers: axum::http::HeaderMap) -> axum::response::Response {
    use axum::response::IntoResponse;
    let raw_host = headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("127.0.0.1:5000")
        .trim();
    let host = if !raw_host.is_empty()
        && raw_host.len() <= 255
        && raw_host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
    {
        raw_host.to_string()
    } else {
        "127.0.0.1:5000".to_string()
    };
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<OpenSearchDescription xmlns=\"http://a9.com/-/spec/opensearch/1.1/\">\n\
<ShortName>بگرد</ShortName>\n\
<Description>موتور جستجوی فارسی بگرد — جستجو در وب فارسی</Description>\n\
<InputEncoding>UTF-8</InputEncoding>\n\
<Image width=\"16\" height=\"16\" type=\"image/svg+xml\">http://{host}/favicon.svg</Image>\n\
<Url type=\"text/html\" method=\"get\" template=\"http://{host}/search?q={{searchTerms}}\"/>\n\
<Url type=\"application/json\" method=\"get\" template=\"http://{host}/api/v1/search?q={{searchTerms}}\"/>\n\
<Url type=\"application/x-suggestions+json\" method=\"get\" template=\"http://{host}/api/v1/suggest-os?q={{searchTerms}}\"/>\n\
</OpenSearchDescription>"
    );
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "application/opensearchdescription+xml; charset=utf-8",
        )],
        xml,
    )
        .into_response()
}

async fn font_vazir() -> axum::response::Response {
    use axum::response::IntoResponse;
    match dist_file("fonts/Vazir.woff") {
        Some(bytes) => (
            [
                (axum::http::header::CONTENT_TYPE, "font/woff"),
                (axum::http::header::CACHE_CONTROL, "public, max-age=604800"),
            ],
            bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

const WEB_DIST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/web/dist");

fn dist_file(name: &str) -> Option<Vec<u8>> {
    let clean = name.trim_start_matches('/');
    if clean.is_empty()
        || clean.contains("..")
        || clean.contains('\\')
        || clean.contains('\0')
        || clean.starts_with('/')
    {
        return None;
    }
    let mut parts = 0usize;
    for comp in std::path::Path::new(clean).components() {
        if !matches!(comp, std::path::Component::Normal(_)) {
            return None;
        }
        parts += 1;
    }
    if parts == 0 {
        return None;
    }
    let compile_path = format!("{WEB_DIST}/{clean}");
    if let Ok(bytes) = std::fs::read(&compile_path) {
        return Some(bytes);
    }
    // Running a binary built elsewhere from the repo root.
    std::fs::read(format!("web/dist/{clean}")).ok()
}

/// The React single-page app shell (served for every page route).
async fn spa_index() -> Response {
    match dist_file("index.html") {
        Some(bytes) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CACHE_CONTROL, "no-cache")
            .body(Body::from(bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            axum::response::Html("<!doctype html><html lang=\"fa\" dir=\"rtl\"><meta charset=\"utf-8\"><title>بگرد</title><body style=\"font-family:system-ui;padding:40px;text-align:center\"><h1>بگرد</h1><p>رابط کاربری ساخته نشده است. در پوشهٔ <code>web</code> دستور <code>npm install &amp;&amp; npm run build</code> را اجرا کنید.</p></body></html>".to_string()),
        )
            .into_response(),
    }
}

async fn spa_js() -> Response {
    spa_file("app.js")
}

async fn spa_css() -> Response {
    spa_file("app.css")
}

async fn spa_wild(Path(path): Path<String>) -> Response {
    spa_file(&path)
}

fn spa_file(path: &str) -> Response {
    let path = path.to_string();
    let Some(bytes) = dist_file(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let ctype = if path.ends_with(".js") || path.ends_with(".mjs") {
        "text/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else if path.ends_with(".woff") {
        "font/woff"
    } else if path.ends_with(".woff2") {
        "font/woff2"
    } else if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else {
        "application/octet-stream"
    };
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, ctype)
        .header(header::CACHE_CONTROL, cache)
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn home(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> axum::response::Html<String> {
    let user = current_user(&state, &headers);
    let (domains, trending, vocab, edges) = {
        let idx = state.index.read().await;
        (
            idx.domain_counts(),
            idx.trending(8),
            idx.vocabulary_len(),
            idx.learned_edge_count(),
        )
    };
    // Topic chips + top-site cards from the automatically built site-topic
    // profiles (refreshed by the sorter/topic pipeline).
    let (topic_chips, site_cards) = {
        let store = state.topics.read().await;
        let mut tcount: HashMap<String, usize> = HashMap::new();
        for p in store.sites.values() {
            if let Some((t, _)) = p.topics.first() {
                if !t.is_empty() {
                    *tcount.entry(t.clone()).or_insert(0) += 1;
                }
            }
        }
        let mut tv: Vec<(String, usize)> = tcount.into_iter().collect();
        tv.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let chips: String = tv
            .into_iter()
            .take(10)
            .map(|(t, n)| {
                format!(
                    "<a class=\"chip\" href=\"/search?q={}\">{} <small style=\"opacity:.65\">{}</small></a>",
                    urlencode(&format!("topic:{}", t)),
                    html_escape(&t),
                    fa_num(n)
                )
            })
            .collect();
        let mut profiles: Vec<&SiteTopicProfile> = store.sites.values().collect();
        profiles.sort_by(|a, b| b.pages.cmp(&a.pages).then_with(|| a.domain.cmp(&b.domain)));
        let cards: String = profiles
            .into_iter()
            .take(6)
            .filter(|p| p.pages >= 1)
            .map(|p| {
                let topic = p
                    .topics
                    .first()
                    .map(|(t, _)| t.clone())
                    .unwrap_or_else(|| "عمومی".into());
                let desc = if !p.summary.is_empty() {
                    p.summary.clone()
                } else {
                    format!("{} موضوع · {} صفحه", topic, fa_num(p.pages))
                };
                format!(
                    "<a class=\"topiccard\" href=\"/search?q={}\"><b>{}</b><span>{}</span></a>",
                    urlencode(&format!("site:{}", p.domain)),
                    html_escape(&p.domain),
                    html_escape(&desc)
                )
            })
            .collect();
        (chips, cards)
    };
    let site_count = domains.len();
    let chips: String = trending
        .iter()
        .map(|t| {
            format!(
                "<button type=\"button\" class=\"chip\" data-q=\"{}\">{}</button>",
                html_escape(t),
                html_escape(t)
            )
        })
        .collect();
    let examples = ["دیجیاتو", "هوش مصنوعی", "بازار", "آپارات"]
        .iter()
        .map(|t| {
            format!(
                "<button type=\"button\" class=\"chip\" data-q=\"{t}\">{t}</button>"
            )
        })
        .collect::<Vec<_>>()
        .join("");
    let ai_prompts = [
        ("یک ایدهٔ کسب‌وکار نوین پیشنهاد بده", "ایده برای کسب‌وکار"),
        ("آخرین اخبار فناوری را خلاصه کن", "خلاصهٔ اخبار فناوری"),
        ("تفاوت هوش مصنوعی و یادگیری ماشین چیست؟", "هوش مصنوعی چیست؟"),
    ];
    let ai_chips: String = ai_prompts
        .iter()
        .map(|(prompt, label)| {
            format!(
                "<a class=\"chip\" href=\"/ai?q={}\"><span style=\"color:var(--brand)\">✦</span> {}</a>",
                urlencode(prompt),
                html_escape(label)
            )
        })
        .collect();
    let body = format!(
        "<header class=\"homebar\"><a class=\"toplink\" href=\"/ai\">✦ AI Mode</a><a class=\"toplink\" href=\"/about\">درباره</a><span class=\"spacer\"></span>{userw}</header>\
<div class=\"hero\">\
<div class=\"biglogo\">{SVG_SEARCH}<h1>بگرد</h1></div>\
<p class=\"tag\">موتور جستجوی فارسی — سریع، دقیق و بی‌تبلیغ</p>\
{search}\
<div class=\"chips\"><span class=\"lab\">جستجوهای داغ:</span>{trending}</div>\
<div class=\"chips\">{examples}</div>\
<div class=\"chips\" style=\"margin-top:10px\">{aichips}</div>\
<div class=\"statsline\">📚 {} سایت ایندکس‌شده · 🧠 {} واژه آموخته‌شده · 🔗 {} ارتباط مفهومی · 🤖 خزش خودکار</div></div>\
<div class=\"homesechead\">موضوعات پرتکرار ایندکس</div>\
<div class=\"chips\">{topics}</div>\
<div class=\"homesechead\">سایت‌های برجسته و موضوع خودکار آن‌ها</div>\
<div class=\"topicgrid\">{sitecards}</div>\
<footer class=\"pagefoot\"><a href=\"/api/v1/stats\">آمار ایندکس</a>·<a href=\"/api/v1/crawler\">وضعیت خزنده</a>·<a href=\"/api/v1/topics\">موضوعات سایت‌ها</a>·<a href=\"/api/v1/ai/status\">عامل AI</a>·<a href=\"/api/v1/features\">فهرست امکانات</a>·<a href=\"/health\">وضعیت سرور</a></footer>",
        fa_num(site_count),
        fa_num(vocab),
        fa_num(edges),
        search = search_form("", false),
        trending = chips,
        examples = examples,
        aichips = ai_chips,
        userw = user_widget(user.as_ref()),
        topics = topic_chips,
        sitecards = site_cards,
    );
    axum::response::Html(page("بگرد — موتور جستجوی فارسی", &body))
}

async fn results_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(p): Query<SearchParams>,
) -> axum::response::Html<String> {
    let q = p.q.clone().unwrap_or_default();
    let page_no = p.page.unwrap_or(0);
    let sort = p.sort.clone().unwrap_or_else(|| "relevance".into());
    let tab = p.tab.clone().unwrap_or_default();
    let safe_search = state.resolve_safe_search(parse_safe_search_param(p.safe_search.as_ref()));
    let out = run_search(&state, &q, PER_PAGE, page_no, &sort, "all", false, safe_search).await;
    let elapsed_ms = out.took_ms;
    let (id_key, user) = identity_key(&state, &headers);
    if !q.trim().is_empty() {
        if let Ok(store) = state.store.lock() {
            store.log_user_search(&id_key, &q);
        }
    }
    let qenc = urlencode(&q);
    let all_cur = if tab != "sites" && sort != "newest" { " cur" } else { "" };
    let news_cur = if sort == "newest" && tab != "sites" { " cur" } else { "" };
    let sites_cur = if tab == "sites" { " cur" } else { "" };
    let tabs = format!(
        "<nav class=\"tabs\" aria-label=\"بخش‌های جستجو\">\
<a class=\"tab{all_cur}\" href=\"/search?q={qenc}\">همه</a>\
<a class=\"tab ai\" href=\"/ai?q={qenc}\">✦ AI Mode</a>\
<a class=\"tab{news_cur}\" href=\"/search?q={qenc}&sort=newest\">اخبار</a>\
<a class=\"tab{sites_cur}\" href=\"/search?q={qenc}&tab=sites\">سایت‌ها</a></nav>"
    );

    let mut body = format!(
        "<div class=\"topbar\"><a class=\"brand\" href=\"/\">{SVG_SEARCH}<span>بگرد</span></a>{search}\
<div class=\"topactions\">\
<button class=\"iconbtn\" id=\"copyBtn\" type=\"button\" aria-label=\"کپی پیوند جستجو\" title=\"کپی پیوند جستجو\">🔗</button>\
<button class=\"iconbtn\" id=\"shareBtn\" type=\"button\" aria-label=\"اشتراک‌گذاری جستجو\" title=\"اشتراک‌گذاری\">↗</button>\
<button class=\"iconbtn\" id=\"printBtn\" type=\"button\" aria-label=\"چاپ نتایج\" title=\"چاپ\">🖨</button>\
<button class=\"iconbtn\" id=\"helpBtn\" type=\"button\" aria-label=\"راهنمای عملگرها\" title=\"راهنما\">؟</button>\
{userw}{theme}</div></div>{tabs}",
        search = search_form(&q, true),
        theme = theme_btn(),
        userw = user_widget(user.as_ref()),
        tabs = tabs,
    );
    let ai_overview_html = if !q.trim().is_empty()
        && !out.has_operator
        && !out.results.is_empty()
        && tab != "sites"
    {
        format!(
            "<section class=\"aiov\" id=\"aiOverview\" data-q=\"{q}\">\
<div class=\"aiov-main\">\
<div class=\"aiov-head\"><span class=\"sparkle\">✦</span> AI Overview <span class=\"aiov-badge\">آزمایشی · مبتنی بر منابع ایندکس</span></div>\
<div class=\"aiov-loading\" id=\"aiovLoading\">\
<div class=\"ai-stage\"><span class=\"ai-dot\"></span><span id=\"aiovStage\">در حال جستجو در وب و انتخاب منابع…</span></div>\
<div class=\"shimmer w90\"></div><div class=\"shimmer w75\"></div><div class=\"shimmer w85\"></div><div class=\"shimmer w60\"></div></div>\
<div class=\"aiov-body md\" id=\"aiovBody\"></div>\
<button class=\"aiov-more\" id=\"aiovMore\" type=\"button\" hidden>نمایش بیشتر ▾</button>\
<div class=\"aiov-actions\" id=\"aiovActions\" hidden>\
<a class=\"chip\" href=\"/ai?q={qenc}\">✦ ادامه در AI Mode</a>\
<button class=\"chip\" id=\"aiovCopy\" type=\"button\">کپی پاسخ</button>\
<a class=\"chip\" href=\"/search?q={qenc}&sort=newest\">اخبار مرتبط</a></div>\
</div>\
<aside class=\"aiov-side\" id=\"aiovSources\" hidden><div class=\"srcpanel\" id=\"srcPanel\"></div></aside>\
</section>",
            q = html_escape(&q),
            qenc = qenc,
        )
    } else {
        String::new()
    };
    let hl_terms: Vec<String> = scoring_terms(&parse_query(&q));
    let mut meta_badges = String::new();
    meta_badges.push_str(&format!(
        "<span class=\"badge intent\">قصد: {}</span>",
        html_escape(&out.intent_label)
    ));
    if !out.topic.is_empty() {
        meta_badges.push_str(&format!(
            "<span class=\"badge topic\">موضوع: {}</span>",
            html_escape(&out.topic)
        ));
    }
    if !out.lang.is_empty() && out.lang != "und" {
        meta_badges.push_str(&format!(
            "<span class=\"badge\">{}</span>",
            html_escape(&out.lang)
        ));
    }
    if out.is_question {
        meta_badges.push_str("<span class=\"badge\">پرسشی</span>");
    }
    if out.has_operator {
        meta_badges.push_str("<span class=\"badge\">دارای عملگر</span>");
    }
    body.push_str(&format!(
        "<p class=\"countline\">حدود {} نتیجه برای «{}» — {} میلی‌ثانیه {}</p>",
        fa_num(out.count),
        html_escape(&q),
        fa_num(elapsed_ms as usize),
        meta_badges
    ));
    // Recent searches (filled from localStorage in JS).
    if !q.trim().is_empty() {
        body.push_str("<div class=\"chips recentchips\" id=\"recentChips\" aria-label=\"جستجوهای اخیر\"></div>");
    }
    if !ai_overview_html.is_empty() {
        body.push_str(&ai_overview_html);
    }
    // Toolbar: sort toggle, facet chips and advanced search tools.
    let sort_href = |s: &str| {
        if q.is_empty() {
            format!("/search?sort={}", urlencode(s))
        } else {
            format!("/search?q={}&sort={}", urlencode(&q), urlencode(s))
        }
    };
    let rel_cur = if out.sort == "relevance" { " class=\"cur\"" } else { "" };
    let new_cur = if out.sort == "newest" { " class=\"cur\"" } else { "" };
    let sort_links = format!(
        "<div class=\"sortlinks\"><span>مرتب‌سازی:</span><a{rel_cur} href=\"{}\">مرتبط‌ترین</a><a{new_cur} href=\"{}\">جدیدترین</a></div>",
        sort_href("relevance"),
        sort_href("newest")
    );
    let mut facet_chips = String::new();
    let facet_link = |value: &str, count: usize, prefix: &str| -> String {
        let op = format!("{prefix}{value}");
        let active = is_operator_active(&q, &op);
        let newq = toggle_operator(&q, &op);
        let mut href = format!("/search?q={}", urlencode(&newq));
        if out.sort == "newest" {
            href.push_str("&sort=newest");
        }
        format!(
            "<a class=\"facet{}\" href=\"{}\">{}<b>{}</b></a>",
            if active { " active" } else { "" },
            href,
            html_escape(value),
            fa_num(count)
        )
    };
    if !out.facets.topics.is_empty() {
        facet_chips.push_str("<span class=\"lab\">موضوع:</span>");
        for f in out.facets.topics.iter().take(6) {
            facet_chips.push_str(&facet_link(&f.value, f.count, "topic:"));
        }
    }
    if !out.facets.languages.is_empty() {
        facet_chips.push_str("<span class=\"lab\">زبان:</span>");
        for f in out.facets.languages.iter().take(4) {
            facet_chips.push_str(&facet_link(&f.value, f.count, "lang:"));
        }
    }
    if !out.facets.domains.is_empty() {
        facet_chips.push_str("<span class=\"lab\">دامنه:</span>");
        for f in out.facets.domains.iter().take(4) {
            facet_chips.push_str(&facet_link(&f.value, f.count, "site:"));
        }
    }
    if !out.facets.years.is_empty() {
        facet_chips.push_str("<span class=\"lab\">سال:</span>");
        for f in out.facets.years.iter().take(3) {
            let op = format!("after:{}-01-01", f.value);
            let active = is_operator_active(&q, &op);
            let newq = toggle_operator(&q, &op);
            facet_chips.push_str(&format!(
                "<a class=\"facet{}\" href=\"/search?q={}\">{}<b>{}</b></a>",
                if active { " active" } else { "" },
                urlencode(&newq),
                html_escape(&f.value),
                fa_num(f.count)
            ));
        }
    }
    body.push_str(&format!(
        "<div class=\"toolbar\">{sort_links}<div class=\"filters\">{facet_chips}</div>\
<details class=\"tools\"><summary>ابزارهای پیشرفته جستجو (دامنه، زبان، موضوع، سال)</summary>\
<form id=\"toolForm\">\
<label>دامنه<input id=\"toolSite\" list=\"siteList\" placeholder=\"digiato.com\" inputmode=\"url\"></label>\
<label>زبان<input id=\"toolLang\" list=\"langList\" placeholder=\"fa\"></label>\
<label>موضوع<input id=\"toolTopic\" list=\"topicList\" placeholder=\"فناوری\"></label>\
<label>از سال<input id=\"toolYear\" inputmode=\"numeric\" maxlength=\"4\" placeholder=\"2025\"></label>\
<button type=\"submit\">اعمال فیلترها</button></form></details></div>\
<datalist id=\"siteList\">{sites}</datalist><datalist id=\"langList\">fa en ar</datalist><datalist id=\"topicList\">{topics}</datalist>",
        sites = out.facets.domains.iter().map(|f| format!("<option value=\"{}\">", html_escape(&f.value))).collect::<String>(),
        topics = out.facets.topics.iter().map(|f| format!("<option value=\"{}\">", html_escape(&f.value))).collect::<String>(),
    ));
    if let Some(fix) = &out.did_you_mean {
        body.push_str(&format!(
            "<div class=\"dym\">شاید منظورتان <a href=\"/search?q={}\">{}</a> بود؟</div>",
            urlencode(fix),
            html_escape(fix)
        ));
    }
    if out.results.is_empty() && !q.is_empty() && out.did_you_mean.is_none() {
        body.push_str(
            "<div class=\"empty\">نتیجه‌ای برای این جستجو پیدا نشد.<br>\
چند پیشنهاد: املای کلمات را بررسی کنید؛ کلمات کوتاه‌تری امتحان کنید؛ \
یا از عملگرها استفاده کنید: <code>site:digiato.com</code>، \
<code>\"عبارت دقیق\"</code>، <code>-کلمه</code> برای حذف، <code>intitle:کلمه</code> برای عنوان، \
و <code>topic:فناوری</code> برای فیلتر موضوعی.</div>",
        );
        if !out.suggestions.is_empty() {
            let chips: String = out
                .suggestions
                .iter()
                .take(6)
                .map(|s| {
                    format!(
                        "<a class=\"chip\" href=\"/search?q={}\">{}</a>",
                        urlencode(s),
                        html_escape(s)
                    )
                })
                .collect();
            body.push_str(&format!(
                "<div class=\"related\"><h3>پیشنهادهای جستجو</h3><div class=\"chips\">{chips}</div></div>"
            ));
        }
    }
    if tab == "sites" {
        let mut cards = String::from("<div class=\"sitegrid\">");
        for f in &out.facets.domains {
            let sample = out
                .results
                .iter()
                .find(|r| r.domain == f.value)
                .map(|r| r.title.clone())
                .unwrap_or_default();
            cards.push_str(&format!(
                "<a class=\"sitecard\" href=\"/search?q={}\" title=\"{}\"><span class=\"fav\"><img src=\"/favicon/{dom}\" alt=\"\" loading=\"lazy\" referrerpolicy=\"no-referrer\" onerror=\"this.remove()\"></span><div><b>{dom}</b><span>{} نتیجه در این صفحه</span><br><span>{sample}</span></div></a>",
                urlencode(&format!("site:{}", f.value)),
                html_escape(&f.value),
                fa_num(f.count),
                dom = html_escape(&f.value),
                sample = html_escape(&sample)
            ));
        }
        cards.push_str("</div>");
        body.push_str(&cards);
    } else {
        body.push_str("<div class=\"results\">");
        for r in &out.results {
            let initial: String = r.domain.chars().next().unwrap_or('?').to_string();
            let badges = format!(
                "{}{}{}",
                if r.topic.is_empty() {
                    String::new()
                } else {
                    format!("<span class=\"badge topic\">{}</span>", html_escape(&r.topic))
                },
                if r.lang.is_empty() {
                    String::new()
                } else {
                    format!("<span class=\"badge\">{}</span>", html_escape(&r.lang))
                },
                if r.published_at.is_empty() {
                    String::new()
                } else {
                    format!("<span class=\"badge\">{}</span>", html_escape(&r.published_at))
                }
            );
            let sitelinks_html = if r.sitelinks.is_empty() {
                String::new()
            } else {
                let mut s = String::from("<div class=\"sitelinks\">");
                for l in &r.sitelinks {
                    s.push_str(&format!(
                        "<a class=\"sitelink\" href=\"{}\"><span><span class=\"st\">{}</span><span class=\"sd\">{}</span></span>{SVG_CHEV}</a>",
                        html_escape(&l.url),
                        html_escape(&l.title),
                        html_escape(&l.description)
                    ));
                }
                s.push_str("</div>");
                s
            };
            body.push_str(&format!(
                "<article class=\"result\" data-rank=\"{rank}\">\
    <div class=\"rhead\"><span class=\"fav\"><img src=\"/favicon/{dom}\" alt=\"\" loading=\"lazy\" referrerpolicy=\"no-referrer\" onerror=\"this.remove()\"><span>{initial}</span></span>\
    <div><div class=\"rsite\">{dom}{badges}</div><div class=\"rurl\">{crumb}</div></div></div>\
    <a class=\"rtitle\" href=\"{url}\">{title}</a>\
    <p class=\"snippet\">{snip}</p>{sitelinks_html}\
    <a class=\"more\" href=\"/search?q={siteq}\">نتایج بیشتر از {dom} »</a></article>",
                rank = r.rank,
                initial = html_escape(&initial),
                dom = html_escape(&r.domain),
                badges = badges,
                crumb = breadcrumb(&r.url, &r.domain),
                url = html_escape(&r.url),
                title = if r.title.is_empty() { html_escape(&r.url) } else { highlight_title(&r.title, &hl_terms) },
                snip = r.snippet_html,
                sitelinks_html = sitelinks_html,
                siteq = urlencode(&format!("site:{}", r.domain)),
            ));
        }
        body.push_str("</div>");
        // Pagination (page is 0-based internally, displayed 1-based), with
        // previous/next controls and the current sort preserved.
        if out.count > 0 {
            let total_pages = (out.count + PER_PAGE - 1) / PER_PAGE;
            let page_href = |pno: usize| {
                let mut h = format!("/search?q={}&page={}", urlencode(&q), pno);
                if out.sort == "newest" {
                    h.push_str("&sort=newest");
                }
                h
            };
            let mut pager = String::from("<nav class=\"pager\" aria-label=\"صفحه‌بندی نتایج\">");
            if page_no > 0 {
                pager.push_str(&format!("<a href=\"{}\">« قبلی</a>", page_href(page_no - 1)));
            }
            for pno in 0..total_pages.min(20) {
                let cur = if pno == page_no { " class=\"cur\"" } else { "" };
                pager.push_str(&format!(
                    "<a{cur} href=\"{}\">{}</a>",
                    page_href(pno),
                    fa_num(pno + 1)
                ));
            }
            if page_no + 1 < total_pages {
                pager.push_str(&format!("<a href=\"{}\">بعدی »</a>", page_href(page_no + 1)));
            }
            pager.push_str("</nav>");
            body.push_str(&pager);
        }
    }
    // Related searches: themes from top results, falling back to trending
    // terms when no theme was extracted (or there were no hits).
    {
        let idx = state.index.read().await;
        let mut related = out.related_searches.clone();
        if related.is_empty() {
            let qterms = tokenize(&q);
            related = idx
                .trending(12)
                .into_iter()
                .filter(|t| !qterms.iter().any(|x| x == t))
                .take(6)
                .collect();
        }
        if !related.is_empty() && !q.is_empty() {
            let chips: String = related
                .iter()
                .map(|t| {
                    format!(
                        "<a class=\"chip\" href=\"/search?q={}\">{}</a>",
                        urlencode(t),
                        html_escape(t)
                    )
                })
                .collect();
            body.push_str(&format!(
                "<section class=\"related\"><h3>جستجوهای مرتبط</h3><div class=\"chips\">{chips}</div></section>"
            ));
        }
        if !out.suggestions.is_empty() && !out.results.is_empty() {
            let chips: String = out
                .suggestions
                .iter()
                .take(6)
                .map(|s| {
                    format!(
                        "<a class=\"chip\" href=\"/search?q={}\">{}</a>",
                        urlencode(s),
                        html_escape(s)
                    )
                })
                .collect();
            body.push_str(&format!(
                "<section class=\"related\"><h3>جستجوهای پیشنهادی</h3><div class=\"chips\">{chips}</div></section>"
            ));
        }
    }
    body.push_str("<footer class=\"pagefoot\">بگرد — نتایج از ایندکس ما می‌آیند؛ برای افزودن سایت از API خزش استفاده کنید.</footer>");
    axum::response::Html(page(&format!("نتایج: {q}"), &body))
}

fn is_operator_active(q: &str, op: &str) -> bool {
    let op_lower = op.trim().to_lowercase();
    q.split_whitespace().any(|w| w.to_lowercase() == op_lower)
}

fn toggle_operator(q: &str, op: &str) -> String {
    let op_lower = op.trim().to_lowercase();
    let active = is_operator_active(q, op);
    let base = q
        .split_whitespace()
        .filter(|w| w.to_lowercase() != op_lower)
        .collect::<Vec<_>>()
        .join(" ");
    if active {
        base
    } else if base.trim().is_empty() {
        op.to_string()
    } else {
        format!("{} {}", base.trim(), op)
    }
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}


// ---------------------------------------------------------------------------
// SSR pages: AI Mode, auth, account
// ---------------------------------------------------------------------------

fn svg_logo() -> &'static str {
    "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 32 32\"><circle cx=\"14\" cy=\"14\" r=\"9\" fill=\"none\" stroke=\"#8b5e3c\" stroke-width=\"4\"/><path d=\"M21 21l7 7\" stroke=\"#d4a373\" stroke-width=\"4\" stroke-linecap=\"round\"/></svg>"
}

fn json_in_script(v: &serde_json::Value) -> String {
    serde_json::to_string(v)
        .unwrap_or_else(|_| "{}".into())
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
}

fn ai_thread_rows(threads: &[crate::store::Thread], active: Option<i64>) -> String {
    if threads.is_empty() {
        return "<div style=\"font-size:.78rem;color:var(--faint);padding:6px 12px\">هنوز گفتگویی ندارید.</div>".to_string();
    }
    let mut out = String::new();
    for t in threads {
        let id = if Some(t.id) == active { " cur" } else { "" };
        let title = if t.title.trim().is_empty() { "گفتگوی بدون عنوان" } else { t.title.trim() };
        out.push_str(&format!(
            "<div class=\"ai-threadrow{id}\" data-title=\"{tl}\"><button type=\"button\" class=\"ai-threadlink\" data-id=\"{tid}\"><span class=\"tt\">{title}</span></button><button type=\"button\" class=\"ai-rowbtn\" data-del-thread=\"{tid}\" title=\"حذف گفتگو\" aria-label=\"حذف گفتگو\">✕</button></div>",
            tl = html_escape(&title.to_lowercase()),
            title = html_escape(title),
            tid = t.id,
        ));
    }
    out
}

fn ai_notebook_rows(notebooks: &[crate::store::Notebook]) -> String {
    if notebooks.is_empty() {
        return "<div style=\"font-size:.78rem;color:var(--faint);padding:6px 12px\">دفترچه‌ای ندارید.</div>".to_string();
    }
    let mut out = String::new();
    for n in notebooks {
        out.push_str(&format!(
            "<div class=\"ai-nbrow\"><button type=\"button\" class=\"ai-nblink\" data-nb=\"{}\">📓 <span class=\"tt\">{}</span></button></div>",
            n.id,
            html_escape(&n.title)
        ));
    }
    out
}

async fn ai_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(p): Query<HashMap<String, String>>,
) -> axum::response::Html<String> {
    let (key, user) = identity_key(&state, &headers);
    let initial_q = p.get("q").cloned().unwrap_or_default();
    let thread_id: Option<i64> = p.get("thread").and_then(|s| s.parse::<i64>().ok());
    let (threads, notebooks) = {
        let store = state.store.lock().unwrap();
        (
            store.list_threads(&key, 100),
            store.list_notebooks(&key),
        )
    };
    let thread_rows = ai_thread_rows(&threads, thread_id);
    let notebook_rows = ai_notebook_rows(&notebooks);
    let userw = user_widget(user.as_ref());
    let greeting = "سلام، امروز چه چیزی را بررسی کنیم؟";
    let boot = json!({
        "threadId": thread_id,
        "initialQ": if initial_q.trim().is_empty() { Value::Null } else { Value::String(initial_q.clone()) },
        "lastQuery": initial_q,
        "notebooks": notebooks.iter().map(|n| json!({"id": n.id, "title": n.title, "notes": n.notes})).collect::<Vec<_>>(),
    });
    let boot_js = json_in_script(&boot);
    let body = format!(
        r#"<div class="ai-shell" id="aiPage">
<aside class="ai-side" id="aiSide" aria-label="نوار کناری AI Mode">
<div class="ai-logo"><a href="/">{logo}<span>بگرد</span></a><button class="ai-closebtn" id="aiSideClose" type="button" aria-label="بستن">✕</button></div>
<button class="ai-new" id="aiNew" type="button"><span>＋</span> گفتگوی جدید</button>
<div class="ai-searchwrap"><input id="aiSearchThreads" type="search" placeholder="جستجو در گفتگوها…" aria-label="جستجو در گفتگوها"></div>
<a class="ai-navitem" href="/search">🔎 جستجوی وب</a>
<a class="ai-navitem" href="/">🏠 صفحهٔ اصلی</a>
<div class="ai-sechead">گفتگوهای اخیر</div>
<div id="aiThreadList">{thread_rows}</div>
<div class="ai-sechead" style="display:flex;justify-content:space-between;align-items:center"><span>دفترچه‌ها</span><button type="button" class="ai-rowbtn" id="aiAddNotebook" style="opacity:1" title="دفترچهٔ جدید" aria-label="دفترچهٔ جدید">＋</button></div>
<div id="aiNotebooks">{notebook_rows}</div>
<div class="ai-sidefoot">{userw}<a class="toplink" href="/account">حساب</a><span style="flex:1"></span>{theme}</div>
</aside>
<div class="ai-main">
<div class="ai-top"><button class="hamb" id="aiSideToggle" type="button" aria-label="منو">☰</button><b style="color:var(--brand)">✦ AI Mode</b><span class="spacer"></span><a class="toplink" href="/search">جستجوی وب</a>{userw}{theme}</div>
<div class="ai-scroll" id="aiScroll"><div class="ai-center">
<div class="ai-greeting" id="aiGreeting">{greeting}<small>پاسخ‌های مبتنی بر منابع ایندکس‌شدهٔ بگرد، با ذکر منبع</small></div>
<div class="ai-msgs" id="aiMessages"></div>
</div></div>
<footer class="ai-footer"><div class="ai-center">
<div class="ai-composer"><textarea id="aiInput" rows="1" placeholder="از AI Mode بپرسید…" aria-label="پرسش از AI Mode"></textarea>
<div class="ai-composer-bar"><button class="ai-plus" id="aiPlus" type="button" title="افزودن" aria-label="افزودن">＋</button><span style="flex:1"></span><button class="ai-send" id="aiSend" type="button"><span>✦</span> AI Mode</button></div></div>
<div class="ai-hint">پاسخ‌ها ممکن است اشتباه باشند؛ منابع را بررسی کنید. Enter برای ارسال، Shift+Enter برای خط جدید.</div>
</div></footer>
</div>
<dialog class="nbdlg" id="nbNewDlg"><h3>دفترچهٔ جدید</h3><input id="nbNewTitle" placeholder="نام دفترچه"><div style="display:flex;gap:8px;justify-content:flex-end;margin-top:12px"><button class="ai-act" id="nbNewCancel" type="button">انصراف</button><button class="ai-send" id="nbNewSave" type="button">ساختن</button></div></dialog>
<dialog class="nbdlg" id="nbViewDlg"><h3><span id="nbViewTitle">دفترچه</span><button class="ai-act" id="nbViewClose" type="button">بستن</button></h3><div id="nbNotes"></div><textarea id="nbNoteInput" rows="2" placeholder="یادداشت جدید…"></textarea><div style="display:flex;gap:8px;justify-content:space-between;margin-top:10px"><button class="ai-send" id="nbAddNote" type="button">افزودن یادداشت</button><button class="ai-act" id="nbDelete" type="button">حذف دفترچه</button></div></dialog>
</div>
<script>window.__AI_BOOT__={boot_js};</script>"#,
        logo = svg_logo(),
        greeting = greeting,
        theme = theme_btn(),
    );
    axum::response::Html(page_class("AI Mode — بگرد", &body, "ai-body"))
}

fn auth_page(mode: &str) -> String {
    let signup = mode == "signup";
    let title = if signup { "ثبت‌نام در بگرد" } else { "ورود به بگرد" };
    let heading = if signup { "ساخت حساب کاربری" } else { "ورود به حساب" };
    let sub = if signup {
        "گفتگوهای AI Mode، دفترچه‌ها و تاریخچهٔ جستجو را ذخیره کنید."
    } else {
        "برای ادامه به حساب بگرد وارد شوید."
    };
    let extra = if signup {
        "<div class=\"field\"><span>نام نمایشی (اختیاری)</span><input name=\"display_name\" autocomplete=\"nickname\" maxlength=\"60\"></div>\
<div class=\"field\"><span>ایمیل (اختیاری)</span><input name=\"email\" type=\"email\" autocomplete=\"email\"></div>"
    } else {
        ""
    };
    let alt = if signup {
        "حساب دارید؟ <a href=\"/login\">وارد شوید</a>"
    } else {
        "حساب ندارید؟ <a href=\"/signup\">ثبت‌نام کنید</a>"
    };
    let body = format!(
        r#"<div class="auth-wrap"><div class="logo">{logo}<span>بگرد</span></div>
<h1>{heading}</h1><p class="sub">{sub}</p>
<form id="authForm" data-mode="{mode}" novalidate>
<div class="field"><span>نام کاربری</span><input name="username" autocomplete="username" required minlength="3" maxlength="32" dir="ltr"></div>
{extra}
<div class="field"><span>گذرواژه</span><input name="password" type="password" autocomplete="{ac}" required minlength="8"></div>
<div class="auth-err" id="authErr" role="alert"></div>
<button class="btn-primary" type="submit">{btn}</button></form>
<p class="auth-alt">{alt}</p></div>"#,
        logo = svg_logo(),
        mode = if signup { "signup" } else { "login" },
        ac = if signup { "new-password" } else { "current-password" },
        btn = if signup { "ساخت حساب" } else { "ورود" },
        alt = alt,
    );
    page(title, &body)
}

async fn login_page(Query(_p): Query<HashMap<String, String>>) -> axum::response::Html<String> {
    axum::response::Html(auth_page("login"))
}

async fn signup_page() -> axum::response::Html<String> {
    axum::response::Html(auth_page("signup"))
}

fn fa_date(ts: i64) -> String {
    if ts <= 0 {
        return "—".into();
    }
    let days = (now_unix() as i64 - ts).max(0) / 86400;
    if days == 0 {
        "امروز".into()
    } else {
        format!("{} روز پیش", fa_num(days as usize))
    }
}

async fn about_page(State(state): State<Arc<AppState>>) -> axum::response::Html<String> {
    let (docs, vocab, edges) = {
        let idx = state.index.read().await;
        (idx.docs().len(), idx.vocabulary_len(), idx.learned_edge_count())
    };
    let body = format!(
        r#"<div class="topbar"><a class="brand" href="/">{logo}<span>بگرد</span></a><span style="flex:1"></span><a class="toplink" href="/ai">✦ AI Mode</a><a class="toplink" href="/account">حساب</a>{theme}</div>
<h1 style="font-size:1.5rem">دربارهٔ بگرد</h1>
<p style="line-height:2;color:var(--muted)">بگرد یک موتور جستجوی فارسی‌محور و چندزبانه است که با هستهٔ Rust ساخته شده: رتبه‌بندی BM25F، لایهٔ معنایی، واژگان قابل‌رشد، گراف ارتباط مفهومی، خزندهٔ خودکار با سیاست‌های ربات و صفحه‌های ایندکس، و عامل‌های هوش مصنوعی برای خلاصهٔ نتایج و گفتگوی مبتنی بر منابع.</p>
<div class="account-grid"><div class="statcard"><b>{docs}</b><span>سند ایندکس‌شده</span></div><div class="statcard"><b>{vocab}</b><span>واژهٔ آموخته‌شده</span></div><div class="statcard"><b>{edges}</b><span>ارتباط مفهومی</span></div></div>
<div class="section-card"><h3>امکانات تازه</h3><p style="font-size:.88rem;line-height:2;margin:0;color:var(--muted)">AI Overview روی صفحهٔ نتایج، AI Mode با پاسخ‌های زنده و منبع‌دار، حافظهٔ گفتگو، دفترچه‌ها، بازخورد پاسخ، حساب کاربری با نشست امن، و ابزارهای حرفه‌ای جستجو (عملگرها، فیلترها، مرتب‌سازی، پیشنهادها).</p></div>
<div class="section-card"><h3>APIها</h3><p style="font-size:.86rem;line-height:2;margin:0"><a href="/api/v1/ai/overview?q=هوش+مصنوعی">/api/v1/ai/overview</a> · <a href="/api/v1/ai/status">/api/v1/ai/status</a> · <a href="/api/v1/features">/api/v1/features</a> · <a href="/api/v1/stats">/api/v1/stats</a> · <a href="/health">/health</a></p></div>
<footer class="pagefoot"><a href="/">بازگشت به جستجو</a>·<a href="/ai">AI Mode</a></footer>"#,
        logo = svg_logo(),
        theme = theme_btn(),
        docs = fa_num(docs),
        vocab = fa_num(vocab),
        edges = fa_num(edges),
    );
    axum::response::Html(page("دربارهٔ بگرد", &body))
}

async fn account_page(State(state): State<Arc<AppState>>, headers: HeaderMap) -> axum::response::Html<String> {
    let (key, user) = identity_key(&state, &headers);
    let store = state.store.lock().unwrap();
    let stats = store.user_stats(&key);
    let searches = store.recent_user_searches(&key, 12);
    let threads = store.list_threads(&key, 10);
    let notebooks = store.list_notebooks(&key);
    let recent_html: String = if searches.is_empty() {
        "<span style=\"color:var(--faint);font-size:.82rem\">هنوز جستجویی ثبت نشده.</span>".into()
    } else {
        searches
            .iter()
            .map(|q| format!("<a class=\"chip\" href=\"/search?q={}\">{}</a>", urlencode(q), html_escape(q)))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let threads_html: String = if threads.is_empty() {
        "<span style=\"color:var(--faint);font-size:.84rem\">هنوز گفتگویی ندارید. <a href=\"/ai\">شروع AI Mode</a></span>".into()
    } else {
        threads
            .iter()
            .map(|t| {
                format!(
                    "<div class=\"nbnote\"><a href=\"/ai?thread={}\">{}</a><span style=\"color:var(--faint);font-size:.76rem\">{} پیام · {}</span></div>",
                    t.id,
                    html_escape(if t.title.trim().is_empty() { "گفتگوی بدون عنوان" } else { &t.title }),
                    fa_num(t.message_count.max(0) as usize),
                    fa_date(t.updated_at)
                )
            })
            .collect::<Vec<_>>()
            .join("")
    };
    let notebooks_html: String = if notebooks.is_empty() {
        "<span style=\"color:var(--faint);font-size:.84rem\">دفترچه‌ای ندارید.</span>".into()
    } else {
        notebooks
            .iter()
            .map(|n| {
                format!(
                    "<div class=\"nbnote\"><span>📓 {}</span><span style=\"color:var(--faint);font-size:.76rem\">{} یادداشت</span></div>",
                    html_escape(&n.title),
                    fa_num(n.notes.len())
                )
            })
            .collect::<Vec<_>>()
            .join("")
    };
    let (profile_html, name) = match &user {
        Some(u) => {
            let initial: String = u.display_name.chars().next().unwrap_or('?').to_string();
            (
                format!(
                    r#"<div class="profile-card"><div class="bigav" style="background:{color}">{initial}</div><div><h2>{display}</h2><p>@{username}{email}</p></div><span style="flex:1"></span><button class="ai-act" id="logoutBtn" type="button">خروج</button></div>
<div class="section-card"><h3>ویرایش پروفایل</h3><form id="profileForm">
<div class="field"><span>نام نمایشی</span><input name="display_name" value="{display}" maxlength="60"></div>
<div class="field"><span>ایمیل</span><input name="email" type="email" value="{email_raw}" dir="ltr"></div>
<div style="display:flex;gap:10px;align-items:center"><button class="btn-primary" style="width:auto;padding:9px 22px" type="submit">ذخیره</button><span id="profileMsg" style="font-size:.84rem;color:var(--muted)"></span></div></form></div>"#,
                    color = accounts::avatar_color(&u.username),
                    initial = html_escape(&initial.to_uppercase()),
                    display = html_escape(&u.display_name),
                    username = html_escape(&u.username),
                    email = if u.email.is_empty() { String::new() } else { format!(" · {}", html_escape(&u.email)) },
                    email_raw = html_escape(&u.email),
                ),
                u.display_name.clone(),
            )
        }
        None => (
            format!(
                r#"<div class="profile-card"><div class="bigav" style="background:var(--brand)">؟</div><div><h2>کاربر مهمان</h2><p>برای ذخیرهٔ دائمی گفتگوها و تنظیمات وارد شوید.</p></div><span style="flex:1"></span><a class="signup" href="/login">ورود</a><a class="signin" href="/signup">ثبت‌نام</a></div>
<div class="section-card"><h3>حساب کاربری</h3><p style="font-size:.86rem;color:var(--muted);margin:0">در حالت مهمان، گفتگوها با شناسهٔ مرورگر شما ذخیره می‌شوند. با ساخت حساب، دفترچه‌ها و تاریخچه در همهٔ دستگاه‌ها همگام می‌شود.</p></div>"#
            ),
            "مهمان".to_string(),
        ),
    };
    let body = format!(
        r#"<div class="topbar"><a class="brand" href="/">{logo}<span>بگرد</span></a><span style="flex:1"></span><a class="toplink" href="/ai">✦ AI Mode</a><a class="toplink" href="/">جستجو</a>{theme}</div>
<h1 style="margin:8px 0 2px;font-size:1.45rem">حساب من</h1>
<p style="color:var(--muted);font-size:.86rem;margin:0 0 14px">سلام {name} — خلاصهٔ فعالیت شما در بگرد</p>
{profile}
<div class="account-grid">
<div class="statcard"><b>{t}</b><span>گفتگو</span></div>
<div class="statcard"><b>{m}</b><span>پیام AI</span></div>
<div class="statcard"><b>{n}</b><span>دفترچه</span></div>
<div class="statcard"><b>{s}</b><span>جستجو</span></div>
</div>
<div class="section-card"><h3>جستجوهای اخیر</h3><div class="chips" style="margin:0">{searches}</div></div>
<div class="section-card"><h3>گفتگوهای اخیر AI Mode</h3>{threads}</div>
<div class="section-card"><h3>دفترچه‌ها</h3>{notebooks}</div>
<footer class="pagefoot"><a href="/api/v1/auth/me">API حساب</a>·<a href="/api/v1/ai/status">وضعیت عامل AI</a>·<a href="/api/v1/features">فهرست امکانات</a></footer>"#,
        logo = svg_logo(),
        theme = theme_btn(),
        name = html_escape(&name),
        profile = profile_html,
        t = fa_num(stats.threads.max(0) as usize),
        m = fa_num(stats.messages.max(0) as usize),
        n = fa_num(stats.notebooks.max(0) as usize),
        s = fa_num(stats.searches.max(0) as usize),
        searches = recent_html,
        threads = threads_html,
        notebooks = notebooks_html,
    );
    axum::response::Html(page("حساب من — بگرد", &body))
}


// ---------------------------------------------------------------------------
// Crawl management admin API (`/api/v1/admin/crawl/*`)
// ---------------------------------------------------------------------------

const SITE_TOGGLE_HEADER: &str = "x-begard-disable";

fn apply_site_toggle(
    disabled: &AtomicBool,
    provided: Option<&str>,
    expected: Option<&str>,
) -> Option<bool> {
    let expected = expected?;
    let token = provided?;
    if !crawl_admin::secret_eq(token, expected) {
        return None;
    }
    let next = !disabled.load(Ordering::Acquire);
    disabled.store(next, Ordering::Release);
    Some(next)
}

fn unavailable_page() -> Response {
    let html = r#"<!doctype html><html lang="fa" dir="rtl"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>بگرد</title><style>html,body{margin:0;height:100%}body{background:#F7F5EA;color:#0B3D2E;font-family:Vazirmatn,system-ui,sans-serif;display:flex;align-items:center;justify-content:center;padding:24px;box-sizing:border-box}main{max-width:520px;text-align:center;line-height:1.9}h1{font-size:1.4rem;margin:0 0 12px}p{margin:0;color:#3d5d52}hr{border:0;border-top:1px solid #d6d2be;margin:24px 0}small{color:#6b7f76}</style></head><body><main><h1>بگرد موقتاً در دسترس نیست</h1><p>سرویس در حال حاضر پاسخگو نیست. لطفاً کمی بعد دوباره تلاش کنید.</p><hr><small dir="ltr">Begard is temporarily unavailable. Please try again shortly.</small></main></body></html>"#;
    Response::builder()
        .status(StatusCode::SERVICE_UNAVAILABLE)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::RETRY_AFTER, "60")
        .body(Body::from(html))
        .unwrap_or_else(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())
}

async fn site_toggle_mw(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let expected = state.site_toggle_token.as_deref();
    let provided = req
        .headers()
        .get(SITE_TOGGLE_HEADER)
        .and_then(|v| v.to_str().ok());
    match apply_site_toggle(&state.site_disabled, provided, expected) {
        Some(true) => unavailable_page(),
        Some(false) => next.run(req).await,
        None if state.site_disabled.load(Ordering::Acquire) => unavailable_page(),
        None => next.run(req).await,
    }
}

/// Baseline browser hardening headers for every response. CSP allows the
/// self-hosted SPA bundle, inline style attributes used by React, and
/// same-origin data/font/image assets only.
async fn security_headers_mw(req: Request, next: Next) -> Response {
    let secure = cookies_secure(req.headers());
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    h.insert(
        "referrer-policy",
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    h.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=()"),
    );
    h.insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; media-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'; worker-src 'self'",
        ),
    );
    h.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        "x-permitted-cross-domain-policies",
        HeaderValue::from_static("none"),
    );
    if secure {
        h.insert(
            "strict-transport-security",
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }
    res
}

/// Optional shared-secret gate for `/api/v1/admin/*` when
/// `BEGARD_ADMIN_TOKEN` is set (header `X-Admin-Token` or `?token=`).
async fn admin_auth_mw(
    State(_state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    let protected = path == "/admin"
        || path.starts_with("/admin/")
        || path.starts_with("/api/v1/admin")
        || matches!(
            path.as_str(),
            "/api/v1/reload"
                | "/api/v1/auto-crawl"
                | "/api/v1/crawl"
                | "/api/v1/index-site"
                | "/api/v1/frontier/retry"
                | "/api/v1/sorter/run"
                | "/api/v1/finder-helper/run"
                | "/api/v1/lexicon/grow"
        );
    if protected {
        let expected = crawl_admin::admin_password();
        let header_token = req
            .headers()
            .get("x-admin-token")
            .and_then(|v| v.to_str().ok());
        let authorization = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        let query_token = req
            .uri()
            .query()
            .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("token=")));
        if !crawl_admin::admin_authorized(&expected, header_token, query_token, authorization) {
            let wants_html = path == "/admin" || path.starts_with("/admin/");
            let body = if wants_html {
                "<!doctype html><html lang=\"fa\" dir=\"rtl\"><head><meta charset=\"utf-8\"><title>Begard Admin</title></head><body style=\"font-family:system-ui,Vazirmatn,sans-serif;padding:48px;line-height:1.9\"><h1>401 — رمز مدیریت لازم است</h1><p>برای ورود به پنل مدیریت خزش، نام کاربری دلخواه و رمز مدیریت را در پنجرهٔ مرورگر وارد کنید.</p><hr><p dir=\"ltr\">Admin password required. Use the browser prompt, <code>X-Admin-Token</code>, or <code>?token=</code>.</p></body></html>"
            } else {
                r#"{"ok":false,"error":"admin password required"}"#
            };
            return Response::builder()
                .status(StatusCode::UNAUTHORIZED)
                .header(
                    header::WWW_AUTHENTICATE,
                    "Basic realm=\"Begard Admin\", charset=\"UTF-8\"",
                )
                .header(
                    header::CONTENT_TYPE,
                    if wants_html {
                        "text/html; charset=utf-8"
                    } else {
                        "application/json"
                    },
                )
                .body(Body::from(body))
                .unwrap_or_else(|_| StatusCode::UNAUTHORIZED.into_response());
        }
    }
    next.run(req).await
}

async fn api_admin_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let now = now_unix();
    let snap = {
        match state.store.lock() {
            Ok(st) => {
                let control = CrawlControl::load(&st);
                let discovery = web_discovery::status(
                    &st,
                    control.discovery_enabled,
                    &DiscoveryConfig::from_env(),
                    now,
                );
                let counts = st.queue_counts();
                let status_sources: Vec<Value> = st
                    .queue_status_sources()
                    .into_iter()
                    .map(|(status, source, count)| {
                        json!({"status": status, "source": source, "count": count})
                    })
                    .collect();
                let top_domains: Vec<Value> = st
                    .queue_top_domains(12)
                    .into_iter()
                    .map(|(domain, pending, in_progress, failed, crawled)| {
                        json!({
                            "domain": domain, "pending": pending,
                            "in_progress": in_progress, "failed": failed, "crawled": crawled
                        })
                    })
                    .collect();
                let failures = st
                    .queue_search(&QueueFilter {
                        status: Some("failed".into()),
                        sort: Some("attempts".into()),
                        limit: 15,
                        ..Default::default()
                    })
                    .1;
                let audit = st.audit_recent(40);
                let suggestions = st.suggestions_recent(20);
                let (cache_rows, cache_due) = st.http_cache_stats();
                let seen_urls = st.seen_count();
                let mut domains: Vec<_> = st.domain_stats_all().into_values().collect();
                domains.sort_by(|a, b| {
                    b.fetches
                        .cmp(&a.fetches)
                        .then_with(|| b.new_pages.cmp(&a.new_pages))
                        .then_with(|| a.domain.cmp(&b.domain))
                });
                let domains: Vec<Value> = domains
                    .into_iter()
                    .take(80)
                    .map(|d| {
                        json!({
                            "domain": d.domain, "fetches": d.fetches,
                            "new_pages": d.new_pages, "stale_streak": d.stale_streak,
                            "productivity": d.productivity, "updated_at": d.updated_at
                        })
                    })
                    .collect();
                Some((
                    control, discovery, counts, status_sources, top_domains, failures, audit,
                    suggestions, cache_rows, cache_due, seen_urls, domains,
                ))
            }
            Err(_) => None,
        }
    };
    let Some((
        control,
        discovery,
        counts,
        status_sources,
        top_domains,
        failures,
        audit,
        suggestions,
        cache_rows,
        cache_due,
        seen_urls,
        domains,
    )) = snap
    else {
        return Json(json!({"ok": false, "error": "store unavailable"}));
    };
    let (docs, vocabulary, learned_edges) = {
        let idx = state.index.read().await;
        (idx.len(), idx.vocabulary_len(), idx.learned_edge_count())
    };
    let crawler = state
        .crawl_status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    let w = &state.crawler_workers;
    Json(json!({
        "ok": true,
        "now": now,
        "control": control,
        "discovery": discovery,
        "effective": {
            "auto": state.auto_crawl.load(Ordering::Relaxed),
            "paused": control.paused,
            "auto_loop_on": state.auto_crawl.load(Ordering::Relaxed) && control.auto_enabled && !control.paused,
            "window": state.crawl_window.load(Ordering::Relaxed),
            "safe_search_forced": control.safe_search_forced,
            "search_agent": state.effective_search_agent(),
            "ai_sort": state.effective_ai_sort(),
            "web_fetch": state.effective_web_fetch(),
            "rescue": state.effective_rescue(),
            "sorter_agent": state.effective_sorter_agent(),
            "finder_helper_agent": state.effective_finder_helper_agent(),
            "result_agent": state.effective_result_agent(),
        },
        "counts": {
            "pending": counts.pending,
            "in_progress": counts.in_progress,
            "crawled": counts.crawled,
            "failed": counts.failed,
        },
        "queue_status_source": status_sources,
        "top_domains": top_domains,
        "failures": failures,
        "audit": audit,
        "suggestions": suggestions,
        "domains": domains,
        "http_cache": {"rows": cache_rows, "due": cache_due},
        "seen_urls": seen_urls,
        "docs": docs,
        "unsafe_docs": state.store.lock().map(|st| st.unsafe_doc_count()).unwrap_or(0),
        "vocabulary": vocabulary,
        "learned_edges": learned_edges,
        "crawler": crawler,
        "workers": {
            "workers": w.workers,
            "new_site": w.new_site,
            "main_section": w.main_section,
            "misc_page": w.misc_page,
        },
        "rss_mb": crawl_admin::process_rss_mb(),
        "agents": agents_snapshot(&state),
        "result_agent": state.result_agent_config.public_info(),
        "ai_cache_rows": state.store.lock().map(|st| st.ai_cache_count()).unwrap_or(0),
    }))
}

/// Unified snapshot of every non-chat background agent: spec, enabled flag,
/// interval, deterministic fallback description and live run telemetry.
async fn api_agents(State(state): State<Arc<AppState>>) -> Json<Value> {
    let list = agents_snapshot(&state);
    Json(json!({
        "ok": true,
        "count": list.len(),
        "agents": list,
        "result_agent": state.result_agent_config.public_info(),
        "search_agent": state.ai.config.public_info(),
        "note": "The chat/summary AI agent is separate and optional; every background/crawl/sorting agent shares this registry and has a deterministic fallback when LLMs are disabled.",
    }))
}

/// Admin force-run of the unified result-quality/sorting agent. Runs the
/// deterministic quality gate + keyless external search + crawl/index rescue
/// even when the background loop is off.
async fn api_admin_agents_result_run(State(state): State<Arc<AppState>>) -> Json<Value> {
    let report = result_agent_tick(&state, true).await;
    if let Ok(st) = state.store.lock() {
        st.audit_log("admin", "result-agent.run", &report.message);
    }
    Json(json!({
        "ok": true,
        "report": report,
        "agents": agents_snapshot(&state),
    }))
}

/// Clear every cached AI answer, AI-sort assessment and rescue cooldown row.
async fn api_admin_cache_clear(State(state): State<Arc<AppState>>) -> Json<Value> {
    let removed = match state.store.lock() {
        Ok(st) => {
            let n = st.clear_ai_cache();
            st.audit_log("admin", "cache.clear", &format!("removed={n}"));
            n
        }
        Err(_) => 0,
    };
    Json(json!({
        "ok": true,
        "removed": removed,
        "ai_cache_rows": state.store.lock().map(|st| st.ai_cache_count()).unwrap_or(0),
        "message": format!("cleared {removed} AI overview/sort/rescue cache rows"),
    }))
}

async fn api_admin_discovery_run(State(state): State<Arc<AppState>>) -> Json<Value> {
    let report = web_discovery_cycle(&state, true).await;
    let discovery = state.store.lock().ok().map(|st| {
        let control = CrawlControl::load(&st);
        web_discovery::status(
            &st,
            control.discovery_enabled,
            &DiscoveryConfig::from_env(),
            now_unix(),
        )
    });
    Json(json!({"ok": true, "report": report, "discovery": discovery}))
}

async fn api_admin_queue(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Json<Value> {
    let limit = p
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, 500);
    let offset = p.get("offset").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    let filter = QueueFilter {
        status: p.get("status").cloned(),
        domain: p.get("domain").cloned(),
        source: p.get("source").cloned(),
        q: p.get("q").cloned(),
        sort: p.get("sort").cloned(),
        limit,
        offset,
    };
    let (total, items) = state
        .store
        .lock()
        .map(|st| st.queue_search(&filter))
        .unwrap_or((0, Vec::new()));
    Json(json!({
        "ok": true, "total": total, "limit": limit, "offset": offset, "items": items
    }))
}

async fn api_admin_queue_add(
    State(state): State<Arc<AppState>>,
    Json(input): Json<Value>,
) -> Json<Value> {
    let text = if let Some(t) = input.get("text").and_then(|v| v.as_str()) {
        t.to_string()
    } else if let Some(arr) = input.get("urls").and_then(|v| v.as_array()) {
        arr.iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        String::new()
    };
    let priority = input
        .get("priority")
        .and_then(|v| v.as_f64())
        .unwrap_or(2000.0);
    let depth = input.get("depth").and_then(|v| v.as_i64()).unwrap_or(0);
    let source = input
        .get("source")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "admin".into());
    let requeue = input.get("requeue").and_then(|v| v.as_bool()).unwrap_or(true);
    let kick = input.get("kick").and_then(|v| v.as_bool()).unwrap_or(false);
    let (parsed, skipped) = crawl_admin::parse_urls(&text);
    let mut added = 0usize;
    let mut existing = 0usize;
    let mut urls = Vec::new();
    if let Ok(st) = state.store.lock() {
        for p in &parsed {
            match st.queue_admin_add(&p.url, &p.domain, depth, priority, &source, requeue) {
                Ok(true) => {
                    added += 1;
                    urls.push(p.url.clone());
                }
                Ok(false) => existing += 1,
                Err(e) => {
                    let _ = st.audit_log("admin", "queue.add.error", &format!("{}: {e}", p.url));
                }
            }
        }
        let _ = st.audit_log(
            "admin",
            "queue.add",
            &format!("added={added} existing={existing} skipped={} priority={priority} source={source}", skipped.len()),
        );
    }
    if kick && added > 0 {
        let st = state.clone();
        let n = added.clamp(1, 64);
        tokio::spawn(async move {
            let _ = auto_crawl_tick_force(&st, n, true).await;
        });
    }
    Json(json!({
        "ok": true, "added": added, "existing": existing,
        "skipped": skipped, "urls": urls, "priority": priority,
        "depth": depth, "source": source, "kicked": kick && added > 0
    }))
}

async fn api_admin_queue_action(
    State(state): State<Arc<AppState>>,
    Json(input): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let action = input
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let url = input.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let domain = input
        .get("domain")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let status = input.get("status").and_then(|v| v.as_str()).map(|s| s.to_string());
    let priority = input.get("priority").and_then(|v| v.as_f64());
    let delta = input.get("delta").and_then(|v| v.as_f64()).unwrap_or(1000.0);
    let depth = input.get("depth").and_then(|v| v.as_i64());
    let needs_url = |a: &str| matches!(a, "retry" | "requeue" | "boost" | "set_priority" | "set_depth" | "delete");
    if needs_url(&action) && url.trim().is_empty() {
        return Err((StatusCode::BAD_REQUEST, "url is required".into()));
    }
    if matches!(action.as_str(), "delete_domain" | "requeue_domain") && domain.trim().is_empty() {
        return Err((StatusCode::BAD_REQUEST, "domain is required".into()));
    }
    let mut result: Value = json!({"ok": true, "action": action});
    let mut detail = String::new();
    match action.as_str() {
        "retry" | "requeue" => {
            let ok = state
                .store
                .lock()
                .map(|st| st.queue_requeue_url(&url))
                .unwrap_or(false);
            if !ok {
                return Err((StatusCode::NOT_FOUND, "url not found or in progress".into()));
            }
            detail = url.clone();
            result["ok"] = json!(true);
        }
        "boost" => {
            let ok = state
                .store
                .lock()
                .map(|st| st.queue_boost(&url, delta))
                .unwrap_or(false);
            if !ok {
                return Err((StatusCode::NOT_FOUND, "url not found".into()));
            }
            detail = format!("{url} +{delta}");
        }
        "set_priority" => {
            let p = priority.ok_or((StatusCode::BAD_REQUEST, "priority is required".to_string()))?;
            let ok = state
                .store
                .lock()
                .map(|st| st.queue_set_priority(&url, p))
                .unwrap_or(false);
            if !ok {
                return Err((StatusCode::NOT_FOUND, "url not found".into()));
            }
            detail = format!("{url} = {p}");
        }
        "set_depth" => {
            let d = depth.ok_or((StatusCode::BAD_REQUEST, "depth is required".to_string()))?;
            let ok = state
                .store
                .lock()
                .map(|st| st.queue_set_depth(&url, d))
                .unwrap_or(false);
            if !ok {
                return Err((StatusCode::NOT_FOUND, "url not found".into()));
            }
            detail = format!("{url} depth={d}");
        }
        "delete" => {
            let ok = state
                .store
                .lock()
                .map(|st| st.queue_delete_url(&url))
                .unwrap_or(false);
            result["deleted"] = json!(if ok { 1 } else { 0 });
            detail = url.clone();
        }
        "delete_domain" => {
            let n = state
                .store
                .lock()
                .map(|st| st.queue_delete_domain(&domain, status.as_deref()))
                .unwrap_or(0);
            result["removed"] = json!(n);
            detail = format!("{domain} status={:?} removed={n}", status);
        }
        "requeue_domain" => {
            let n = state
                .store
                .lock()
                .map(|st| st.queue_requeue_domain(&domain, priority))
                .unwrap_or(0);
            result["requeued"] = json!(n);
            detail = format!("{domain} requeued={n}");
        }
        "retry_failed" => {
            let n = state.store.lock().map(|st| st.queue_retry_failed()).unwrap_or(0);
            result["requeued"] = json!(n);
            detail = format!("requeued={n}");
        }
        "clear_failed" => {
            let n = state
                .store
                .lock()
                .map(|st| st.queue_clear_status("failed"))
                .unwrap_or(0);
            result["removed"] = json!(n);
            detail = format!("removed={n}");
        }
        "clear_crawled" => {
            let n = state
                .store
                .lock()
                .map(|st| st.queue_clear_status("crawled"))
                .unwrap_or(0);
            result["removed"] = json!(n);
            detail = format!("removed={n}");
        }
        "clear_status" => {
            let st_name = status.clone().unwrap_or_default();
            if !matches!(st_name.as_str(), "pending" | "failed" | "crawled" | "in_progress") {
                return Err((StatusCode::BAD_REQUEST, "invalid status".into()));
            }
            let n = state
                .store
                .lock()
                .map(|st| st.queue_clear_status(&st_name))
                .unwrap_or(0);
            result["removed"] = json!(n);
            detail = format!("status={st_name} removed={n}");
        }
        "reset_in_progress" => {
            let n = state
                .store
                .lock()
                .map(|st| st.queue_reset_in_progress())
                .unwrap_or(0);
            result["reset"] = json!(n);
            detail = format!("reset={n}");
        }
        "drop_indexed" => {
            let known: HashSet<String> = {
                let idx = state.index.read().await;
                idx.docs()
                    .iter()
                    .map(|d| clean_domain(&d.domain))
                    .collect()
            };
            let n = state
                .store
                .lock()
                .map(|st| st.queue_drop_indexed(&known))
                .unwrap_or(0);
            result["removed"] = json!(n);
            detail = format!("removed={n}");
        }
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("unknown action: {action}"),
            ))
        }
    }
    if let Ok(st) = state.store.lock() {
        st.audit_log("admin", &format!("queue.{action}"), &detail);
    }
    Ok(Json(result))
}

async fn api_admin_control(
    State(state): State<Arc<AppState>>,
    Json(patch): Json<CrawlControlPatch>,
) -> Json<Value> {
    let workers = state.crawler_workers.workers.max(1);
    let control = match state.store.lock() {
        Ok(st) => {
            let cur = CrawlControl::load(&st);
            let next = cur.apply(&patch).save(&st);
            st.audit_log("admin", "control", &serde_json::to_string(&next).unwrap_or_default());
            Some(next)
        }
        Err(_) => None,
    };
    let Some(control) = control else {
        return Json(json!({"ok": false, "error": "store unavailable"}));
    };
    state
        .auto_crawl
        .store(control.auto_enabled, Ordering::Relaxed);
    if control.window_override > 0 {
        state
            .crawl_window
            .store(control.window_override.clamp(1, workers), Ordering::Relaxed);
    }
    Json(json!({
        "ok": true,
        "control": control,
        "effective": {
            "auto": state.auto_crawl.load(Ordering::Relaxed),
            "paused": control.paused,
            "auto_loop_on": state.auto_crawl.load(Ordering::Relaxed) && control.auto_enabled && !control.paused,
            "window": state.crawl_window.load(Ordering::Relaxed),
            "safe_search_forced": control.safe_search_forced,
            "search_agent": state.effective_search_agent(),
            "ai_sort": state.effective_ai_sort(),
            "web_fetch": state.effective_web_fetch(),
            "rescue": state.effective_rescue(),
            "sorter_agent": state.effective_sorter_agent(),
            "finder_helper_agent": state.effective_finder_helper_agent(),
            "result_agent": state.effective_result_agent(),
        }
    }))
}

async fn api_admin_tick(
    State(state): State<Arc<AppState>>,
    Json(input): Json<Value>,
) -> Response {
    let workers = state.crawler_workers.workers.max(1);
    let control = state
        .store
        .lock()
        .map(|st| CrawlControl::load(&st))
        .unwrap_or_default();
    let force = input.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
    if control.paused && !force {
        return json_error(
            StatusCode::CONFLICT,
            "crawler is paused; resume it or force the tick",
        );
    }
    let batch = input
        .get("batch")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .filter(|n| *n > 0)
        .unwrap_or(if control.batch > 0 {
            control.batch
        } else {
            workers
        })
        .clamp(1, 1024);
    let report = auto_crawl_tick_force(&state, batch, force).await;
    if let Ok(st) = state.store.lock() {
        st.audit_log(
            "admin",
            "tick",
            &format!("batch={batch} force={force} -> {}", report.message),
        );
    }
    Json(json!({"ok": true, "report": report})).into_response()
}

async fn api_admin_export(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Response {
    let format = p.get("format").cloned().unwrap_or_else(|| "csv".into());
    let filter = QueueFilter {
        status: p.get("status").cloned(),
        domain: p.get("domain").cloned(),
        source: p.get("source").cloned(),
        q: p.get("q").cloned(),
        sort: p.get("sort").cloned(),
        limit: 10_000,
        offset: 0,
    };
    let (total, items) = state
        .store
        .lock()
        .map(|st| st.queue_search(&filter))
        .unwrap_or((0, Vec::new()));
    if format == "json" {
        return Json(json!({"ok": true, "total": total, "items": items})).into_response();
    }
    // Quote CSV cells and neutralize spreadsheet formula prefixes so crawled
    // titles/errors cannot execute as formulas when the export is opened.
    let esc = |v: &str| {
        let guarded = if v.starts_with(['=', '+', '-', '@', '\t', '\r']) {
            format!("'{v}")
        } else {
            v.to_string()
        };
        format!("\"{}\"", guarded.replace('"', "\"\""))
    };
    let mut out = String::from("url,domain,status,depth,priority,attempts,source,updated_at,last_error\n");
    for r in items {
        out.push_str(&format!(
            "{},{},{},{},{:.2},{},{},{},{}\n",
            esc(&r.url),
            esc(&r.domain),
            esc(&r.status),
            r.depth,
            r.priority,
            r.attempts,
            esc(&r.source),
            r.updated_at,
            esc(&r.last_error)
        ));
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/csv; charset=utf-8")
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"begard-frontier.csv\"",
        )
        .body(Body::from(out))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn api_admin_audit(
    State(state): State<Arc<AppState>>,
    Query(p): Query<HashMap<String, String>>,
) -> Json<Value> {
    let limit = p
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(100)
        .clamp(1, crawl_admin::AUDIT_LIMIT_MAX);
    let items = state
        .store
        .lock()
        .map(|st| st.audit_recent(limit))
        .unwrap_or_default();
    Json(json!({"ok": true, "items": items}))
}

async fn api_admin_purge_domain(
    State(state): State<Arc<AppState>>,
    Json(input): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let raw = input.get("domain").and_then(|v| v.as_str()).unwrap_or("");
    let domain = crawl_admin::normalize_domain_pattern(raw);
    if domain.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "domain is required".into()));
    }
    let do_queue = input.get("queue").and_then(|v| v.as_bool()).unwrap_or(true);
    let do_index = input.get("index").and_then(|v| v.as_bool()).unwrap_or(true);
    let _guard = state.crawl_lock.lock().await;
    let mut queue_removed = 0usize;
    let mut docs_removed = 0usize;
    let mut docs_left = 0usize;
    if do_queue {
        if let Ok(st) = state.store.lock() {
            queue_removed = st.queue_delete_domain(&domain, None);
        }
    }
    if do_index {
        let old = {
            let idx = state.index.read().await;
            idx.docs().to_vec()
        };
        let before = old.len();
        let mut remaining: Vec<Doc> = old
            .into_iter()
            .filter(|d| !crawl_admin::domain_matches(&d.domain, &domain))
            .collect();
        for (i, d) in remaining.iter_mut().enumerate() {
            d.id = i;
        }
        docs_removed = before - remaining.len();
        if docs_removed > 0 {
            let new_index = tokio::task::spawn_blocking(move || Index::from_docs(remaining))
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            let _persist = state.persist_lock.lock().await;
            if let Err(e) =
                block_cpu(|| write_docs_json(&state.data_dir, new_index.docs()))
            {
                return Err((StatusCode::INTERNAL_SERVER_ERROR, format!("save docs failed: {e}")));
            }
            let docs_clone = new_index.docs().to_vec();
            let model_clone = new_index.learned_model().clone();
            replace_index(&state, new_index).await;
            if let Ok(mut st) = state.store.lock() {
                let _ = st.sync_docs(&docs_clone);
                let _ = st.save_model(&model_clone);
            }
            if let Ok(mut seen) = state.last_seen.lock() {
                *seen = file_stamp(&state.data_dir);
            }
            let _ = tokio::task::spawn_blocking(trim_allocator).await;
        }
        docs_left = {
            let idx = state.index.read().await;
            idx.len()
        };
    }
    if let Ok(st) = state.store.lock() {
        st.audit_log(
            "admin",
            "purge_domain",
            &format!("domain={domain} queue_removed={queue_removed} docs_removed={docs_removed}"),
        );
    }
    // Keep the homepage aggregate cache from serving purged data.
    if let Ok(mut hc) = state.home_cache.lock() {
        *hc = None;
    }
    Ok(Json(json!({
        "ok": true, "domain": domain, "queue_removed": queue_removed,
        "docs_removed": docs_removed, "docs_left": docs_left,
    })))
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(spa_index))
        .route("/search", get(spa_index))
        .route("/app.js", get(spa_js))
        .route("/app.css", get(spa_css))
        .route("/assets/{*path}", get(spa_wild))
        .route("/api/v1/search", get(api_search))
        .route("/api/v1/search-config", get(api_search_config))
        .route(
            "/api/v1/live-feedback",
            get(api_live_feedback_log).post(api_live_feedback),
        )
        .route("/api/v1/ai-sort", post(api_ai_sort))
        .route(
            "/api/v1/suggest-site",
            get(api_suggest_site_list).post(api_suggest_site),
        )
        .route("/api/v1/suggest", get(api_suggest))
        .route("/api/v1/suggest-os", get(api_suggest_os))
        .route("/api/v1/history", get(api_history).delete(api_history_delete))
        .route("/api/v1/trending", get(api_trending))
        .route("/api/v1/stats", get(api_stats))
        .route("/api/v1/home", get(api_home))
        .route("/api/v1/crawler", get(api_crawler))
        .route("/api/v1/auto-crawl", post(api_auto_crawl))
        .route("/api/v1/admin/crawl/status", get(api_admin_status))
        .route("/api/v1/admin/crawl/queue", get(api_admin_queue))
        .route("/api/v1/admin/crawl/queue/add", post(api_admin_queue_add))
        .route("/api/v1/admin/crawl/queue/action", post(api_admin_queue_action))
        .route("/api/v1/admin/crawl/control", post(api_admin_control))
        .route("/api/v1/admin/crawl/discovery/run", post(api_admin_discovery_run))
        .route("/api/v1/admin/agents/result-sort/run", post(api_admin_agents_result_run))
        .route("/api/v1/admin/agents/result/run", post(api_admin_agents_result_run))
        .route("/api/v1/admin/crawl/cache/clear", post(api_admin_cache_clear))
        .route("/api/v1/agents", get(api_agents))
        .route("/api/v1/admin/crawl/tick", post(api_admin_tick))
        .route("/api/v1/admin/crawl/export", get(api_admin_export))
        .route("/api/v1/admin/crawl/audit", get(api_admin_audit))
        .route("/api/v1/admin/crawl/purge-domain", post(api_admin_purge_domain))
        .route("/api/v1/learned", get(api_learned))
        .route("/api/v1/crawl", post(api_crawl))
        .route("/api/v1/index-site", post(api_index_site))
        .route("/api/v1/site", get(api_site_pages))
        .route("/api/v1/frontier", get(api_frontier))
        .route("/api/v1/frontier/retry", post(api_frontier_retry))
        .route("/api/v1/link-score", get(api_link_score))
        .route("/api/v1/robots", get(api_robots))
        .route("/api/v1/features", get(api_features))
        .route("/api/v1/sorter", get(api_sorter))
        .route("/api/v1/sorter/run", post(api_sorter_run))
        .route("/api/v1/finder-helper", get(api_finder_helper))
        .route("/api/v1/finder-helper/run", post(api_finder_helper_run))
        .route("/api/v1/search-agent", get(api_ai_status))
        .route("/api/v1/lexicon", get(api_lexicon))
        .route("/api/v1/lexicon/grow", post(api_lexicon_grow))
        .route("/api/v1/topics", get(api_topics))
        .route("/api/v1/query-intel", get(api_query_intel))
        .route("/api/v1/transliterate", get(api_transliterate))
        .route("/robots.txt", get(self_robots))
        .route("/sitemap.xml", get(self_sitemap))
        .route("/api/v1/reload", post(api_reload))
        .route("/ai", get(spa_index))
        .route("/login", get(spa_index))
        .route("/signup", get(spa_index))
        .route("/suggest-site", get(spa_index))
        .route("/account", get(spa_index))
        .route("/about", get(spa_index))
        .route("/admin", get(spa_index))
        .route("/admin/crawl", get(spa_index))
        .route("/api/v1/ai/stream", get(api_ai_stream))
        .route("/api/v1/ai/overview", get(api_ai_overview))
        .route("/api/v1/ai/status", get(api_ai_status))
        .route("/api/v1/ai/threads", get(api_ai_threads).post(api_ai_thread_create))
        .route("/api/v1/ai/threads/{id}", get(api_ai_thread_get).delete(api_ai_thread_delete).post(api_ai_thread_rename))
        .route("/api/v1/ai/feedback", post(api_ai_feedback))
        .route("/api/v1/notebooks", get(api_notebooks).post(api_notebook_create))
        .route("/api/v1/notebooks/{id}", delete(api_notebook_delete))
        .route("/api/v1/notebooks/{id}/notes", post(api_note_create))
        .route("/api/v1/notebooks/{id}/notes/{note_id}", delete(api_note_delete))
        .route("/api/v1/auth/signup", post(api_auth_signup))
        .route("/api/v1/auth/login", post(api_auth_login))
        .route("/api/v1/auth/logout", post(api_auth_logout))
        .route("/api/v1/auth/me", get(api_auth_me))
        .route("/api/v1/auth/profile", post(api_auth_profile))
        .route("/health", get(health))
        .route("/opensearch.xml", get(opensearch))
        .route("/favicon.svg", get(favicon_svg))
        .route("/favicon/{domain}", get(domain_favicon))
        .route("/fonts/Vazir.woff", get(font_vazir))
        .layer(middleware::from_fn_with_state(state.clone(), admin_auth_mw))
        .layer(middleware::from_fn_with_state(state.clone(), guest_identity_mw))
        .layer(middleware::from_fn_with_state(state.clone(), site_toggle_mw))
        .layer(middleware::from_fn(security_headers_mw))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_urls_extracts_public_links_only() {
        let urls = query_urls("این صفحه را بخوان https://digiato.com/ و http://127.0.0.1/x و https://fa.wikipedia.org/wiki/هوش_مصنوعی");
        assert_eq!(urls.len(), 2);
        assert!(urls[0].starts_with("https://digiato.com/"));
        assert!(query_urls("بدون لینک").is_empty());
    }

    #[test]
    fn suggest_site_extracts_links_from_free_text() {
        let urls = extract_suggested_urls(
            "لطفاً این سایت رو خزش کن https://Example.ir/new?x=1، و این یکی example.org و نه localhost",
        );
        assert_eq!(urls.len(), 2);
        assert!(urls[0].starts_with("https://example.ir/new"));
        assert!(urls[1].starts_with("https://example.org"));
        assert!(extract_suggested_urls("hello world no link").is_empty());
        assert!(extract_suggested_urls("http://127.0.0.1/admin").is_empty());
        assert!(extract_suggested_urls("http://localhost./admin").is_empty());
        assert!(extract_suggested_urls("http://user:pass@example.com/").is_empty());
        assert!(extract_suggested_urls("file:///etc/passwd").is_empty());
    }

    #[test]
    fn cookies_secure_tracks_https_forwarding() {
        let mut h = HeaderMap::new();
        assert!(!cookies_secure(&h));
        h.insert("x-forwarded-proto", HeaderValue::from_static("https, http"));
        assert!(cookies_secure(&h));
        let mut h2 = HeaderMap::new();
        h2.insert("forwarded", HeaderValue::from_static("for=1.2.3.4;proto=https"));
        assert!(cookies_secure(&h2));
        assert!(!cookie_header("s", "v", 10, true, false).contains("Secure"));
        assert!(cookie_header("s", "v", 10, true, true).contains("Secure"));
    }

    #[test]
    fn dist_file_rejects_path_traversal() {
        assert!(dist_file("../Cargo.toml").is_none());
        assert!(dist_file("fonts/../../Cargo.toml").is_none());
        assert!(dist_file("/etc/passwd").is_none());
        assert!(dist_file("fonts\\..\\app.js").is_none());
        assert!(dist_file("").is_none());
    }

    #[test]
    fn robots_origin_validates_scheme_and_preserves_port() {
        assert_eq!(robots_origin("example.com").unwrap(), "https://example.com");
        assert_eq!(
            robots_origin("http://example.com:8080/path?q=1").unwrap(),
            "http://example.com:8080"
        );
        assert_eq!(
            robots_origin("https://fa.wikipedia.org/wiki/پایتون").unwrap(),
            "https://fa.wikipedia.org"
        );
        assert!(robots_origin("file:///etc/passwd").is_err());
        assert!(robots_origin("ftp://example.com/").is_err());
        assert!(robots_origin("http://127.0.0.1/").is_err());
        assert!(robots_origin("http://localhost./").is_err());
        assert!(robots_origin("http://user:pass@example.com/").is_err());
        assert!(robots_origin("not-a-url").is_err());
        assert!(robots_origin("https://singlelabel/").is_err());
        assert!(robots_origin("").is_err());
    }

    #[test]
    fn fallback_icon_is_local_svg_with_letter() {
        let (bytes, mime) = fallback_icon_svg("www.wikipedia.org");
        assert_eq!(mime, "image/svg+xml");
        let svg = String::from_utf8(bytes).unwrap();
        assert!(svg.contains("<svg"));
        assert!(svg.contains(">W</text>"));
        assert!(!svg.contains("google"));
    }

    #[test]
    fn facet_operator_toggle_adds_and_removes() {
        assert!(is_operator_active("topic:فناوری گوشی", "topic:فناوری"));
        assert!(!is_operator_active("گوشی", "topic:فناوری"));
        assert_eq!(toggle_operator("گوشی", "topic:فناوری"), "گوشی topic:فناوری");
        assert_eq!(toggle_operator("گوشی topic:فناوری", "topic:فناوری"), "گوشی");
        assert_eq!(toggle_operator("", "topic:فناوری"), "topic:فناوری");
        assert!(is_operator_active("site:digiato.com", "SITE:digiato.com"));
    }

    #[test]
    fn fa_number_helper_is_persian() {
        assert_eq!(fa_num(12), "۱۲");
        assert_eq!(fa_num(0), "۰");
    }

    #[test]
    fn live_web_fetch_gate_only_for_precise_and_news_intents() {
        assert!(should_live_web_fetch("news"));
        assert!(should_live_web_fetch("factual"));
        assert!(!should_live_web_fetch("definition"));
        assert!(!should_live_web_fetch("howto"));
        assert!(!should_live_web_fetch("general"));
    }

    #[tokio::test]
    async fn disabled_search_agent_blocks_overview_and_stream() {
        let dir = std::env::temp_dir().join(format!(
            "begard-agent-gate-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::env::set_var("AI_AGENT_ENABLED", "0");
        let raw = AppState::new(Index::from_docs(Vec::new()), dir.clone());
        assert!(!raw.ai.enabled());
        assert!(!raw.ai.config.enabled);
        let state = Arc::new(raw);

        let disabled_json = ai_answer_json(&state, "پایتون چیست؟").await;
        assert_eq!(disabled_json["disabled"], true);
        assert_eq!(disabled_json["sources"].as_array().map(|a| a.len()), Some(0));

        let overview = api_ai_overview(
            State(state.clone()),
            Query(HashMap::new()),
        )
        .await;
        assert_eq!(overview.status(), StatusCode::SERVICE_UNAVAILABLE);
        let stream_resp = api_ai_stream(
            State(state.clone()),
            Query(HashMap::new()),
            HeaderMap::new(),
        )
        .await;
        assert_eq!(stream_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        let status = api_ai_status(State(state.clone())).await;
        assert_eq!(status.0["available"], false);
        assert_eq!(status.0["config"]["enabled"], false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sort_cache_key_separates_safe_and_open_modes() {
        let cands = vec![ai_sort::SortCandidate {
            index: 1,
            title: "t".into(),
            url: "https://example.ir/a".into(),
            domain: "example.ir".into(),
            snippet: "s".into(),
        }];
        let safe = sort_cache_key("model", "پایتون", &cands, true);
        let open = sort_cache_key("model", "پایتون", &cands, false);
        assert_ne!(safe, open);
        assert!(safe.starts_with("sort:v4:safe:"));
        assert!(open.starts_with("sort:v4:open:"));
        // Loose Safe Search parameter parsing.
        let p = |v: &str| parse_safe_search_param(Some(&v.to_string()));
        assert_eq!(p("1"), Some(true));
        assert_eq!(p("on"), Some(true));
        assert_eq!(p("0"), Some(false));
        assert_eq!(p("off"), Some(false));
        assert_eq!(parse_safe_search_param(None), None);
    }

    #[tokio::test]
    async fn search_config_and_admin_control_expose_safe_search_and_flags() {
        let dir = std::env::temp_dir().join(format!(
            "begard-safe-cfg-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&dir);
        let state = Arc::new(AppState::new(Index::from_docs(Vec::new()), dir.clone()));
        let cfg = api_search_config(State(state.clone())).await;
        assert_eq!(cfg.0["safe_search_forced"], false);
        assert_eq!(cfg.0["safe_search_default"], true);
        assert!(cfg.0["effective"]["search_agent"].is_boolean());
        let patch: CrawlControlPatch = serde_json::from_str(
            r#"{"safe_search_forced":true,"search_agent":false,"ai_sort":true}"#,
        )
        .unwrap();
        let resp = api_admin_control(State(state.clone()), Json(patch)).await;
        assert_eq!(resp.0["ok"], true);
        assert_eq!(resp.0["control"]["safe_search_forced"], true);
        assert_eq!(resp.0["effective"]["search_agent"], false);
        assert_eq!(resp.0["effective"]["ai_sort"], true);
        assert!(state.resolve_safe_search(Some(false)));
        assert!(!state.effective_search_agent());
        assert!(state.effective_ai_sort());
        let cfg2 = api_search_config(State(state.clone())).await;
        assert_eq!(cfg2.0["safe_search_forced"], true);
        assert_eq!(cfg2.0["effective"]["search_agent"], false);
        let status = api_ai_status(State(state.clone())).await;
        assert_eq!(status.0["safe_search_forced"], true);
        assert_eq!(status.0["available"], false);
        // JSON null resets the override back to the startup default.
        let reset: CrawlControlPatch = serde_json::from_str(r#"{"search_agent":null}"#).unwrap();
        let resp2 = api_admin_control(State(state.clone()), Json(reset)).await;
        assert_eq!(resp2.0["control"]["search_agent"], serde_json::Value::Null);
        assert_eq!(resp2.0["control"]["safe_search_forced"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn toggle_state_flips_on_matching_secret() {
        let flag = AtomicBool::new(false);
        assert_eq!(apply_site_toggle(&flag, Some("wrong"), Some("s3cr3t")), None);
        assert!(!flag.load(Ordering::Acquire));
        assert_eq!(apply_site_toggle(&flag, Some("s3cr3t"), Some("s3cr3t")), Some(true));
        assert!(flag.load(Ordering::Acquire));
        assert_eq!(apply_site_toggle(&flag, None, Some("s3cr3t")), None);
        assert!(flag.load(Ordering::Acquire));
        assert_eq!(apply_site_toggle(&flag, Some("s3cr3t"), Some("s3cr3t")), Some(false));
        assert!(!flag.load(Ordering::Acquire));
        assert_eq!(apply_site_toggle(&flag, Some("s3cr3t"), None), None);
        assert!(!flag.load(Ordering::Acquire));
    }

    #[test]
    fn unavailable_response_keeps_app_appearance() {
        let resp = unavailable_page();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(resp.headers().get(header::CACHE_CONTROL).unwrap(), "no-store");
    }
}
