//! Durable SQLite storage (WAL mode) for Begard v2:
//! - `docs`: the indexed corpus (authoritative mirror of docs.json)
//! - `vocabulary` / `term_edges`: the automatically learned lexicon
//! - `crawl_queue`: persistent auto-crawl frontier (discovered new sites)
//! - `search_log`: recent queries for trending / popularity
//!
//! Search itself stays in memory (BM25F + semantic + learned layers) for
//! speed; SQLite gives durability across restarts, a crash-safe WAL journal,
//! and a growing learned vocabulary that is updated after every crawl.

use crate::index::Doc;
use serde::{Deserialize, Serialize};
use crate::learn::LearnModel;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};


/// Public account profile (never includes password material).
#[derive(Debug, Clone, Serialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub email: String,
    pub created_at: i64,
}

/// Internal auth row including salt + password hash.
#[derive(Debug, Clone)]
pub struct UserAuth {
    pub user: User,
    pub salt: String,
    pub pass_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Thread {
    pub id: i64,
    pub user_key: String,
    pub title: String,
    pub mode: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub message_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: i64,
    pub thread_id: i64,
    pub role: String,
    pub content: String,
    pub sources_json: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotebookNote {
    pub id: i64,
    pub notebook_id: i64,
    pub content: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Notebook {
    pub id: i64,
    pub user_key: String,
    pub title: String,
    pub created_at: i64,
    pub notes: Vec<NotebookNote>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct UserStats {
    pub threads: i64,
    pub messages: i64,
    pub notebooks: i64,
    pub searches: i64,
}

/// Model discovered by the legacy finder-helper agent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FinderModelRow {
    pub id: String,
    pub owned_by: String,
    pub source: String,
    pub first_seen: i64,
    pub last_seen: i64,
}

/// One finder-helper model benchmark (latency/quality probe on an indexing
/// style prompt) persisted so suggestions survive restarts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FinderBenchmarkRow {
    pub id: i64,
    pub model: String,
    pub ok: bool,
    pub latency_ms: i64,
    pub score: f64,
    pub response_chars: i64,
    pub error: String,
    pub tested_at: i64,
}

/// Model suggestion written by the finder helper for a consuming agent role.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FinderSuggestionRow {
    pub role: String,
    pub model: String,
    pub score: f64,
    pub reason: String,
    pub updated_at: i64,
}

fn row_to_user(r: &rusqlite::Row<'_>) -> rusqlite::Result<User> {
    Ok(User {
        id: r.get(0)?,
        username: r.get(1)?,
        display_name: r.get(2)?,
        email: r.get(3)?,
        created_at: r.get(4)?,
    })
}

fn row_to_thread(r: &rusqlite::Row<'_>) -> rusqlite::Result<Thread> {
    Ok(Thread {
        id: r.get(0)?,
        user_key: r.get(1)?,
        title: r.get(2)?,
        mode: r.get(3)?,
        created_at: r.get(4)?,
        updated_at: r.get(5)?,
        message_count: r.get(6)?,
    })
}

pub struct Store {
    conn: Connection,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuggestedUrl {
    pub url: String,
    pub domain: String,
    pub created_at: i64,
    pub status: String,
    pub attempts: i64,
}

#[derive(Debug, Clone)]
pub struct QueueItem {
    pub url: String,
    pub domain: String,
    pub depth: i64,
    pub priority: f64,
    pub source: String,
}

#[derive(Debug, Clone, Default)]
pub struct HttpCacheEntry {
    pub url: String,
    pub etag: String,
    pub last_modified: String,
    pub content_hash: i64,
    pub status: i64,
    pub fetched_at: i64,
    pub next_recrawl_at: i64,
    pub change_count: i64,
}

#[derive(Debug, Clone, Default)]
pub struct DomainStat {
    pub domain: String,
    pub fetches: u64,
    pub new_pages: u64,
    pub stale_streak: u32,
    /// EWMA of per-fetch new-page rate (Mwmbl seed-domain new-page score).
    pub productivity: f64,
    pub updated_at: i64,
}

/// Full frontier row for the crawl-management API/CLI/TUI.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QueueRow {
    pub url: String,
    pub domain: String,
    pub depth: i64,
    pub priority: f64,
    pub status: String,
    pub attempts: i64,
    pub source: String,
    pub updated_at: i64,
    pub last_error: String,
}

/// Filter/pagination for frontier listing (`queue_search`).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QueueFilter {
    pub status: Option<String>,
    pub domain: Option<String>,
    pub source: Option<String>,
    pub q: Option<String>,
    /// "priority" (default), "updated", "attempts", "url", "domain"
    pub sort: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

/// One crawl-management audit entry.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AuditEntry {
    pub id: i64,
    pub ts: i64,
    pub actor: String,
    pub action: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct QueueCounts {
    pub pending: usize,
    pub crawled: usize,
    pub failed: usize,
    pub in_progress: usize,
}

fn db_path(dir: &Path) -> PathBuf {
    dir.join("begard.db")
}

/// Build SQL conditions + numbered values for the allow/block domain policy.
/// Placeholders start at `start` and are used as `?N`.
fn policy_where(allow: &[String], block: &[String], start: usize) -> (String, Vec<rusqlite::types::Value>) {
    let mut sql = String::new();
    let mut vals: Vec<rusqlite::types::Value> = Vec::new();
    let mut idx = start;
    let mut clause = |pat: &str, idx: &mut usize, vals: &mut Vec<rusqlite::types::Value>| -> Option<String> {
        let p = crate::crawl_admin::normalize_domain_pattern(pat);
        if p.is_empty() {
            return None;
        }
        let a = *idx;
        let b = *idx + 1;
        *idx += 2;
        vals.push(rusqlite::types::Value::Text(p.clone()));
        vals.push(rusqlite::types::Value::Text(format!("%.{p}")));
        Some(format!("(domain = ?{a} OR domain LIKE ?{b})"))
    };
    let allow_parts: Vec<String> = allow
        .iter()
        .filter_map(|p| clause(p, &mut idx, &mut vals))
        .collect();
    if !allow_parts.is_empty() {
        sql.push_str(&format!(" AND ({})", allow_parts.join(" OR ")));
    }
    let block_parts: Vec<String> = block
        .iter()
        .filter_map(|p| clause(p, &mut idx, &mut vals))
        .collect();
    if !block_parts.is_empty() {
        sql.push_str(&format!(" AND NOT ({})", block_parts.join(" OR ")));
    }
    (sql, vals)
}

fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let path = db_path(dir);
        let conn = Connection::open(&path).map_err(|e| format!("open db: {e}"))?;
        Self::init(conn, path)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
        Self::init(conn, PathBuf::from(":memory:"))
    }

    fn init(conn: Connection, path: PathBuf) -> Result<Self, String> {
        // WAL + NORMAL synchronous: fast concurrent-friendly durable writes
        // (survives process crashes; only risks losing the last transaction on
        // power loss, which docs.json atomic rename also covers).
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        let _ = conn.pragma_update(None, "synchronous", "NORMAL");
        let _ = conn.busy_timeout(std::time::Duration::from_millis(3000));
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS docs (
                id INTEGER PRIMARY KEY,
                url TEXT NOT NULL UNIQUE,
                domain TEXT NOT NULL,
                title TEXT NOT NULL,
                meta_desc TEXT NOT NULL,
                headings TEXT NOT NULL,
                body TEXT NOT NULL,
                lang TEXT NOT NULL,
                published_at TEXT NOT NULL,
                outlinks TEXT NOT NULL,
                unsafe INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_docs_domain ON docs(domain);
            CREATE TABLE IF NOT EXISTS vocabulary (
                term TEXT PRIMARY KEY,
                df INTEGER NOT NULL,
                cf INTEGER NOT NULL,
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS term_edges (
                term TEXT NOT NULL,
                related TEXT NOT NULL,
                weight REAL NOT NULL,
                cooc INTEGER NOT NULL,
                kind TEXT NOT NULL DEFAULT 'learned',
                PRIMARY KEY (term, related)
            );
            CREATE INDEX IF NOT EXISTS idx_edges_term ON term_edges(term, weight DESC);
            CREATE TABLE IF NOT EXISTS crawl_queue (
                url TEXT PRIMARY KEY,
                domain TEXT NOT NULL,
                depth INTEGER NOT NULL DEFAULT 0,
                priority REAL NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT 'pending',
                attempts INTEGER NOT NULL DEFAULT 0,
                source TEXT NOT NULL DEFAULT '',
                updated_at INTEGER NOT NULL DEFAULT 0,
                last_error TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE IF NOT EXISTS crawl_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS crawl_suggestions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_key TEXT NOT NULL,
                username TEXT NOT NULL DEFAULT '',
                url TEXT NOT NULL,
                domain TEXT NOT NULL DEFAULT '',
                message TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_suggestions_user
                ON crawl_suggestions(user_key, created_at DESC);
            CREATE TABLE IF NOT EXISTS http_cache (
                url TEXT PRIMARY KEY,
                etag TEXT NOT NULL DEFAULT '',
                last_modified TEXT NOT NULL DEFAULT '',
                content_hash INTEGER NOT NULL DEFAULT 0,
                status INTEGER NOT NULL DEFAULT 0,
                fetched_at INTEGER NOT NULL DEFAULT 0,
                next_recrawl_at INTEGER NOT NULL DEFAULT 0,
                change_count INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS crawl_seen (
                url TEXT PRIMARY KEY,
                domain TEXT NOT NULL DEFAULT '',
                first_seen INTEGER NOT NULL DEFAULT 0,
                last_seen INTEGER NOT NULL DEFAULT 0,
                visited INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_seen_domain ON crawl_seen(domain);
            CREATE TABLE IF NOT EXISTS crawl_domain_stats (
                domain TEXT PRIMARY KEY,
                fetches INTEGER NOT NULL DEFAULT 0,
                new_pages INTEGER NOT NULL DEFAULT 0,
                stale_streak INTEGER NOT NULL DEFAULT 0,
                productivity REAL NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_queue_status ON crawl_queue(status, priority DESC);
            CREATE TABLE IF NOT EXISTS crawl_audit (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts INTEGER NOT NULL,
                actor TEXT NOT NULL DEFAULT '',
                action TEXT NOT NULL DEFAULT '',
                detail TEXT NOT NULL DEFAULT ''
            );
            CREATE INDEX IF NOT EXISTS idx_audit_ts ON crawl_audit(ts DESC, id DESC);
            CREATE TABLE IF NOT EXISTS search_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                query TEXT NOT NULL,
                hits INTEGER NOT NULL DEFAULT 0,
                ts INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_search_log_ts ON search_log(ts);
            CREATE TABLE IF NOT EXISTS users (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                username TEXT NOT NULL UNIQUE,
                display_name TEXT NOT NULL,
                email TEXT NOT NULL DEFAULT '',
                pass_hash TEXT NOT NULL,
                salt TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS sessions (
                token TEXT PRIMARY KEY,
                user_id INTEGER NOT NULL,
                created_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS threads (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_key TEXT NOT NULL,
                title TEXT NOT NULL,
                mode TEXT NOT NULL DEFAULT 'ai',
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_threads_user ON threads(user_key, updated_at DESC);
            CREATE TABLE IF NOT EXISTS chat_messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                thread_id INTEGER NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                sources_json TEXT NOT NULL DEFAULT '[]',
                created_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_msgs_thread ON chat_messages(thread_id, id);
            CREATE TABLE IF NOT EXISTS message_feedback (
                message_id INTEGER PRIMARY KEY,
                user_key TEXT NOT NULL,
                value INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS notebooks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_key TEXT NOT NULL,
                title TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS notebook_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                notebook_id INTEGER NOT NULL,
                content TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS user_searches (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_key TEXT NOT NULL,
                query TEXT NOT NULL,
                ts INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_user_searches ON user_searches(user_key, ts DESC);
            CREATE TABLE IF NOT EXISTS ai_cache (
                query_key TEXT PRIMARY KEY,
                answer TEXT NOT NULL,
                sources_json TEXT NOT NULL DEFAULT '[]',
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS finder_models (
                id TEXT PRIMARY KEY,
                owned_by TEXT NOT NULL DEFAULT '',
                source TEXT NOT NULL DEFAULT 'models',
                first_seen INTEGER NOT NULL DEFAULT 0,
                last_seen INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS finder_benchmarks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                model TEXT NOT NULL,
                ok INTEGER NOT NULL DEFAULT 0,
                latency_ms INTEGER NOT NULL DEFAULT 0,
                score REAL NOT NULL DEFAULT 0,
                response_chars INTEGER NOT NULL DEFAULT 0,
                error TEXT NOT NULL DEFAULT '',
                tested_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_finder_benchmarks_model ON finder_benchmarks(model, tested_at DESC);
            CREATE TABLE IF NOT EXISTS finder_suggestions (
                role TEXT PRIMARY KEY,
                model TEXT NOT NULL,
                score REAL NOT NULL DEFAULT 0,
                reason TEXT NOT NULL DEFAULT '',
                updated_at INTEGER NOT NULL DEFAULT 0
            );",
        )
        .map_err(|e| format!("init schema: {e}"))?;
        // Lightweight migration for older live DBs.
        let _ = conn.execute(
            "ALTER TABLE crawl_queue ADD COLUMN last_error TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE docs ADD COLUMN unsafe INTEGER NOT NULL DEFAULT 0",
            [],
        );
        // Recover jobs interrupted by a previous process exit.
        let _ = conn.execute(
            "UPDATE crawl_queue SET status='pending' WHERE status='in_progress'",
            [],
        );
        Ok(Store { conn, path })
    }

    /// Tag documents as `unsafe` by normalized URL (used by AI result sorting
    /// and the Safe Search classifier). Returns the number of rows changed.
    pub fn mark_docs_unsafe(&self, urls: &[String]) -> Result<usize, String> {
        if urls.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let mut changed = 0usize;
        {
            let mut stmt = tx
                .prepare("UPDATE docs SET unsafe=1, updated_at=?1 WHERE url=?2 AND unsafe=0")
                .map_err(|e| e.to_string())?;
            let now = now_ts();
            for u in urls {
                let n = stmt.execute(params![now, u]).map_err(|e| e.to_string())?;
                changed += n;
                // Tolerate stored URLs differing only by a trailing slash.
                if n == 0 {
                    let alt = format!("{}/", u.trim_end_matches('/'));
                    let m = stmt.execute(params![now, alt]).map_err(|e| e.to_string())?;
                    changed += m;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed)
    }

    /// Persist `unsafe` flags for an explicit `(url, unsafe)` list (used to
    /// sync the SQLite mirror after loading/backfilling `docs.json`).
    pub fn sync_unsafe_flags(&self, flags: &[(String, bool)]) -> Result<usize, String> {
        if flags.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let mut changed = 0usize;
        {
            let mut stmt = tx
                .prepare("UPDATE docs SET unsafe=?1 WHERE url=?2 AND unsafe!=?1")
                .map_err(|e| e.to_string())?;
            let mut alt = tx
                .prepare("UPDATE docs SET unsafe=?1 WHERE url=?2 AND unsafe!=?1")
                .map_err(|e| e.to_string())?;
            for (u, flag) in flags {
                let v = if *flag { 1i64 } else { 0i64 };
                let n = stmt.execute(params![v, u]).map_err(|e| e.to_string())?;
                changed += n;
                if n == 0 {
                    let trailing = format!("{}/", u.trim_end_matches('/'));
                    let m = alt.execute(params![v, trailing]).map_err(|e| e.to_string())?;
                    changed += m;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed)
    }

    /// Count documents currently tagged unsafe in the SQLite mirror.
    pub fn unsafe_doc_count(&self) -> i64 {
        self.conn
            .query_row("SELECT COUNT(*) FROM docs WHERE unsafe=1", [], |r| r.get(0))
            .unwrap_or(0)
    }

    pub fn load_docs(&self) -> Result<Vec<Doc>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, url, domain, title, meta_desc, headings, body, lang, published_at, outlinks, unsafe
                 FROM docs ORDER BY id",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                let outlinks_json: String = row.get(9)?;
                let outlinks: Vec<String> =
                    serde_json::from_str(&outlinks_json).unwrap_or_default();
                Ok(Doc {
                    id: row.get::<_, i64>(0)? as usize,
                    url: row.get(1)?,
                    domain: row.get(2)?,
                    title: row.get(3)?,
                    meta_desc: row.get(4)?,
                    headings: row.get(5)?,
                    body: row.get(6)?,
                    lang: row.get(7)?,
                    published_at: row.get(8)?,
                    outlinks,
                    unsafe_flag: row.get::<_, i64>(10).unwrap_or(0) != 0,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut docs = Vec::new();
        for r in rows {
            docs.push(r.map_err(|e| e.to_string())?);
        }
        Ok(docs)
    }

    /// Replace the persisted corpus with `docs` in one transaction.
    pub fn sync_docs(&mut self, docs: &[Doc]) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM docs", []).map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO docs
                     (id, url, domain, title, meta_desc, headings, body, lang, published_at, outlinks, unsafe, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                )
                .map_err(|e| e.to_string())?;
            let now = now_ts();
            for d in docs {
                let outlinks = serde_json::to_string(&d.outlinks).map_err(|e| e.to_string())?;
                stmt.execute(params![
                    d.id as i64,
                    d.url,
                    d.domain,
                    d.title,
                    d.meta_desc,
                    d.headings,
                    d.body,
                    d.lang,
                    d.published_at,
                    outlinks,
                    if d.unsafe_flag { 1i64 } else { 0i64 },
                    now
                ])
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    /// Incremental mirror for newly added / refreshed documents (used by the
    /// light crawl tick instead of rewriting the whole docs table each time).
    pub fn upsert_docs(&mut self, docs: &[Doc]) -> Result<(), String> {
        if docs.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT OR REPLACE INTO docs
                     (id, url, domain, title, meta_desc, headings, body, lang, published_at, outlinks, unsafe, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                )
                .map_err(|e| e.to_string())?;
            let now = now_ts();
            for d in docs {
                let outlinks = serde_json::to_string(&d.outlinks).map_err(|e| e.to_string())?;
                stmt.execute(params![
                    d.id as i64,
                    d.url,
                    d.domain,
                    d.title,
                    d.meta_desc,
                    d.headings,
                    d.body,
                    d.lang,
                    d.published_at,
                    outlinks,
                    if d.unsafe_flag { 1i64 } else { 0i64 },
                    now
                ])
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    /// Persist the learned vocabulary and term associations.
    pub fn save_model(&mut self, model: &LearnModel) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM vocabulary", []).map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM term_edges", []).map_err(|e| e.to_string())?;
        {
            let now = now_ts();
            let mut vstmt = tx
                .prepare("INSERT OR REPLACE INTO vocabulary (term, df, cf, updated_at) VALUES (?1, ?2, ?3, ?4)")
                .map_err(|e| e.to_string())?;
            for (term, (df, cf)) in &model.vocab {
                vstmt
                    .execute(params![term, *df as i64, *cf as i64, now])
                    .map_err(|e| e.to_string())?;
            }
            let mut estmt = tx
                .prepare("INSERT OR REPLACE INTO term_edges (term, related, weight, cooc, kind) VALUES (?1, ?2, ?3, ?4, ?5)")
                .map_err(|e| e.to_string())?;
            for e in &model.edge_list {
                estmt
                    .execute(params![e.term, e.related, e.weight, e.cooc as i64, e.kind])
                    .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    // ---- crawl frontier -------------------------------------------------

    pub fn queue_enqueue(
        &self,
        url: &str,
        domain: &str,
        depth: i64,
        priority: f64,
        source: &str,
    ) -> Result<bool, String> {
        // INSERT OR IGNORE keeps existing pending/crawled/failed state, so the
        // frontier doesn't churn on every tick.
        let n = self
            .conn
            .execute(
                "INSERT OR IGNORE INTO crawl_queue (url, domain, depth, priority, status, attempts, source, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 'pending', 0, ?5, ?6)",
                params![url, domain, depth, priority, source, now_ts()],
            )
            .map_err(|e| e.to_string())?;
        Ok(n > 0)
    }

    /// Insert many seed URLs in one transaction (`INSERT OR IGNORE`, so
    /// already-known queue rows are untouched). Returns the number added.
    pub fn queue_enqueue_batch(&mut self, rows: &[(String, String, f64)]) -> Result<usize, String> {
        if rows.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut added = 0usize;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT OR IGNORE INTO crawl_queue
                     (url, domain, depth, priority, status, attempts, source, updated_at)
                     VALUES (?1, ?2, 0, ?3, 'pending', 0, 'seed', ?4)",
                )
                .map_err(|e| e.to_string())?;
            let now = now_ts();
            for (url, domain, priority) in rows {
                if let Ok(n) = stmt.execute(params![url, domain, *priority, now]) {
                    added += n;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(added)
    }

    /// Insert many frontier rows in one transaction with explicit depth,
    /// priority and source (used by page-by-page link discovery and external
    /// host discovery). `INSERT OR IGNORE` keeps existing queue state.
    pub fn queue_enqueue_many(
        &mut self,
        rows: &[(String, String, i64, f64, String)],
    ) -> Result<usize, String> {
        if rows.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut added = 0usize;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT OR IGNORE INTO crawl_queue
                     (url, domain, depth, priority, status, attempts, source, updated_at)
                     VALUES (?1, ?2, ?3, ?4, 'pending', 0, ?5, ?6)",
                )
                .map_err(|e| e.to_string())?;
            let now = now_ts();
            for (url, domain, depth, priority, source) in rows {
                if let Ok(n) = stmt.execute(params![url, domain, depth, priority, source, now]) {
                    added += n;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(added)
    }

    /// Batch-enqueue frontier rows in a single transaction and update the
    /// seen-ledger for newly inserted rows. Used by the seeding loop instead
    /// of thousands of individual autocommit writes while holding the store
    /// mutex (which otherwise stalls `/health` and API requests for ~30s).
    pub fn queue_enqueue_many_with_seen(
        &mut self,
        rows: &[(String, String, i64, f64, String)],
    ) -> Result<usize, String> {
        if rows.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut added = 0usize;
        {
            let mut queue_stmt = tx
                .prepare(
                    "INSERT OR IGNORE INTO crawl_queue
                     (url, domain, depth, priority, status, attempts, source, updated_at)
                     VALUES (?1, ?2, ?3, ?4, 'pending', 0, ?5, ?6)",
                )
                .map_err(|e| e.to_string())?;
            let mut seen_stmt = tx
                .prepare(
                    "INSERT INTO crawl_seen (url, domain, first_seen, last_seen, visited)
                     VALUES (?1, ?2, ?3, ?3, 0)
                     ON CONFLICT(url) DO UPDATE SET
                        last_seen=excluded.last_seen,
                        visited=visited+1",
                )
                .map_err(|e| e.to_string())?;
            let now = now_ts();
            for (url, domain, depth, priority, source) in rows {
                let n = queue_stmt
                    .execute(params![url, domain, depth, priority, source, now])
                    .map_err(|e| e.to_string())?;
                if n > 0 {
                    added += n;
                    seen_stmt
                        .execute(params![url, domain, now])
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(added)
    }

    /// Keep the SQLite WAL bounded during long 24/7 crawling sessions (the
    /// model/doc upserts otherwise grow the WAL into hundreds of MB).
    pub fn wal_checkpoint(&self) {
        let _ = self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }

    /// Whether the frontier has pending rows for a given source (used to
    /// prioritize user-suggested URLs without heavy frontier seeding first).
    pub fn has_pending_source(&self, source: &str) -> bool {
        self.conn
            .query_row(
                "SELECT 1 FROM crawl_queue WHERE status='pending' AND source=?1 LIMIT 1",
                params![source],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    /// User-suggested URL: always (re)activate the frontier row with a high
    /// priority so the crawl-management agent picks it up in the next round.
    /// In-progress rows keep their status to avoid double-fetching.
    pub fn queue_suggest(&self, url: &str, domain: &str, priority: f64) -> Result<bool, String> {
        let n = self
            .conn
            .execute(
                "INSERT INTO crawl_queue (url, domain, depth, priority, status, attempts, source, updated_at)
                 VALUES (?1, ?2, 0, ?3, 'pending', 0, 'user-suggest', ?4)
                 ON CONFLICT(url) DO UPDATE SET
                    priority=excluded.priority,
                    source='user-suggest',
                    depth=excluded.depth,
                    updated_at=excluded.updated_at,
                    status=CASE WHEN crawl_queue.status='in_progress'
                                THEN 'in_progress' ELSE 'pending' END",
                params![url, domain, priority, now_ts()],
            )
            .map_err(|e| e.to_string())?;
        Ok(n > 0)
    }

    /// Requeue an already-known URL (recrawling / freshness refresh), even if
    /// it was `crawled` or `failed` before. `in_progress` rows are untouched.
    pub fn queue_requeue(
        &self,
        url: &str,
        domain: &str,
        depth: i64,
        priority: f64,
        source: &str,
    ) -> Result<bool, String> {
        let n = self
            .conn
            .execute(
                "INSERT INTO crawl_queue (url, domain, depth, priority, status, attempts, source, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 'pending', 0, ?5, ?6)
                 ON CONFLICT(url) DO UPDATE SET
                    status='pending', priority=excluded.priority,
                    depth=excluded.depth, source=excluded.source,
                    updated_at=excluded.updated_at
                 WHERE crawl_queue.status IN ('crawled','failed')",
                params![url, domain, depth, priority, source, now_ts()],
            )
            .map_err(|e| e.to_string())?;
        Ok(n > 0)
    }

    /// Drop pending frontier rows for domains that are already indexed
    /// (keeps the frontier from re-testing sites indexed by bulk crawls).
    pub fn queue_drop_indexed(&self, domains: &std::collections::HashSet<String>) -> usize {
        let mut removed = 0usize;
        for d in domains {
            let key = d.trim_start_matches("www.").to_lowercase();
            if let Ok(n) = self.conn.execute(
                "DELETE FROM crawl_queue WHERE status='pending' AND source != 'user-suggest' AND (domain=?1 OR domain=?2)",
                params![key, format!("www.{key}")],
            ) {
                removed += n;
            }
        }
        removed
    }

    /// Record a user-suggested URL so the suggest-site page can show what
    /// happened to it (queue status is joined live at read time).
    pub fn record_suggestion(
        &self,
        user_key: &str,
        username: &str,
        url: &str,
        domain: &str,
        message: &str,
    ) {
        let now = now_ts();
        let _ = self.conn.execute(
            "INSERT INTO crawl_suggestions (user_key, username, url, domain, message, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![user_key, username, url, domain, message, now],
        );
        let _ = self.conn.execute(
            "DELETE FROM crawl_suggestions WHERE user_key=?1 AND id NOT IN (
                SELECT id FROM crawl_suggestions WHERE user_key=?1 ORDER BY created_at DESC, id DESC LIMIT 200
             )",
            params![user_key],
        );
    }

    /// Recent suggested URLs for one identity, newest first, deduplicated by
    /// URL, with the live frontier status.
    pub fn suggestions_for(&self, user_key: &str, limit: usize) -> Vec<SuggestedUrl> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT s.url, s.domain, s.created_at, COALESCE(q.status, 'queued'), COALESCE(q.attempts, 0)
             FROM crawl_suggestions s
             LEFT JOIN crawl_queue q ON q.url = s.url
             WHERE s.user_key=?1
             ORDER BY s.created_at DESC, s.id DESC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![user_key, (limit.max(1) * 4) as i64], |r| {
            Ok(SuggestedUrl {
                url: r.get(0)?,
                domain: r.get(1)?,
                created_at: r.get(2)?,
                status: r.get(3)?,
                attempts: r.get(4)?,
            })
        }) else {
            return Vec::new();
        };
        let mut out: Vec<SuggestedUrl> = Vec::new();
        for item in rows.flatten() {
            if !out.iter().any(|s| s.url == item.url) {
                out.push(item);
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }

    /// Recent suggested URLs across all users (admin panel / TUI), with live
    /// frontier status joined from `crawl_queue`.
    pub fn suggestions_recent(&self, limit: usize) -> Vec<SuggestedUrl> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT s.url, s.domain, s.created_at, COALESCE(q.status, 'queued'), COALESCE(q.attempts, 0)
             FROM crawl_suggestions s
             LEFT JOIN crawl_queue q ON q.url = s.url
             ORDER BY s.created_at DESC, s.id DESC LIMIT ?1",
        ) else {
            return out;
        };
        if let Ok(rows) = stmt.query_map(params![limit.max(1).min(500) as i64], |r| {
            Ok(SuggestedUrl {
                url: r.get(0)?,
                domain: r.get(1)?,
                created_at: r.get(2)?,
                status: r.get(3)?,
                attempts: r.get(4)?,
            })
        }) {
            for r in rows.flatten() {
                out.push(r);
            }
        }
        out
    }

    /// Read a persisted key/value crawler setting (e.g. recrawl cursor).
    pub fn meta_get(&self, key: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT value FROM crawl_meta WHERE key=?1",
                params![key],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn meta_set(&self, key: &str, value: &str) {
        let _ = self.conn.execute(
            "INSERT INTO crawl_meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        );
    }

    fn claim_batch(&mut self, limit: usize, source: Option<&str>) -> Result<Vec<QueueItem>, String> {
        self.claim_batch_policy(limit, source, &[], &[])
    }

    fn claim_batch_policy(
        &mut self,
        limit: usize,
        source: Option<&str>,
        allow: &[String],
        block: &[String],
    ) -> Result<Vec<QueueItem>, String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut items = Vec::new();
        {
            let (policy, pvals) = policy_where(allow, block, if source.is_some() { 3 } else { 2 });
            let sql = if source.is_some() {
                format!(
                    "SELECT url, domain, depth, priority, source FROM crawl_queue
                     WHERE status='pending' AND source=?2{policy}
                     ORDER BY priority DESC, rowid ASC LIMIT ?1"
                )
            } else {
                format!(
                    "SELECT url, domain, depth, priority, source FROM crawl_queue
                     WHERE status='pending'{policy}
                     ORDER BY priority DESC, rowid ASC LIMIT ?1"
                )
            };
            let mut vals: Vec<rusqlite::types::Value> =
                vec![rusqlite::types::Value::Integer(limit as i64)];
            if let Some(s) = source {
                vals.push(rusqlite::types::Value::Text(s.to_string()));
            }
            vals.extend(pvals);
            let mut stmt = tx.prepare(&sql).map_err(|e| e.to_string())?;
            let map_row = |row: &rusqlite::Row<'_>| {
                Ok(QueueItem {
                    url: row.get(0)?,
                    domain: row.get(1)?,
                    depth: row.get(2)?,
                    priority: row.get(3)?,
                    source: row.get(4)?,
                })
            };
            let rows = stmt
                .query_map(rusqlite::params_from_iter(vals.iter()), map_row)
                .map_err(|e| e.to_string())?;
            for r in rows {
                items.push(r.map_err(|e| e.to_string())?);
            }
        }
        for it in &items {
            tx.execute(
                "UPDATE crawl_queue SET status='in_progress', attempts=attempts+1, updated_at=?1 WHERE url=?2",
                params![now_ts(), it.url],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(items)
    }

    /// Atomically claim up to `limit` pending frontier URLs as `in_progress`.
    pub fn queue_next(&mut self, limit: usize) -> Result<Vec<QueueItem>, String> {
        self.claim_batch(limit, None)
    }

    /// Reset rows left `in_progress` by an interrupted/killed crawl cycle back
    /// to `pending` so no frontier URL is lost across restarts or crashes.
    pub fn queue_reset_in_progress(&self) -> usize {
        self.conn
            .execute(
                "UPDATE crawl_queue SET status='pending', updated_at=?1 WHERE status='in_progress'",
                params![now_ts()],
            )
            .unwrap_or(0)
    }

    /// Wave-500 distinct-site claim: atomically claim up to `limit` pending
    /// URLs, taking at most ONE URL per domain in the first pass (ordered by
    /// priority), then filling any remaining slots with additional URLs from
    /// already-selected domains ordered by priority. This guarantees a wave
    /// of simultaneous requests reaches as many different websites as
    /// possible instead of concentrating on a few large hosts.
    pub fn queue_next_wave(&mut self, limit: usize) -> Result<Vec<QueueItem>, String> {
        self.queue_next_wave_policy(limit, &[], &[])
    }

    /// Wave claim respecting the admin allow/block domain policy. Filtering
    /// happens inside SQL so blocked rows are never claimed and countless
    /// disallowed URLs can never starve the wave.
    pub fn queue_next_wave_policy(
        &mut self,
        limit: usize,
        allow: &[String],
        block: &[String],
    ) -> Result<Vec<QueueItem>, String> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let mut items: Vec<QueueItem> = Vec::new();
        let map_row = |row: &rusqlite::Row<'_>| {
            Ok(QueueItem {
                url: row.get(0)?,
                domain: row.get(1)?,
                depth: row.get(2)?,
                priority: row.get(3)?,
                source: row.get(4)?,
            })
        };
        {
            let (policy, pvals) = policy_where(allow, block, 2);
            let sql = format!(
                "SELECT url, domain, depth, priority, source FROM (
                     SELECT url, domain, depth, priority, source, rowid AS rid,
                            ROW_NUMBER() OVER (
                                PARTITION BY domain
                                ORDER BY priority DESC, rowid ASC
                            ) AS rn
                     FROM crawl_queue
                     WHERE status='pending'{policy}
                 )
                 WHERE rn = 1
                 ORDER BY priority DESC, rid ASC
                 LIMIT ?1"
            );
            let mut vals: Vec<rusqlite::types::Value> =
                vec![rusqlite::types::Value::Integer(limit as i64)];
            vals.extend(pvals);
            let mut stmt = tx.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(vals.iter()), map_row)
                .map_err(|e| e.to_string())?;
            for r in rows {
                items.push(r.map_err(|e| e.to_string())?);
            }
        }
        for it in &items {
            tx.execute(
                "UPDATE crawl_queue SET status='in_progress', attempts=attempts+1, updated_at=?1 WHERE url=?2",
                params![now_ts(), it.url],
            )
            .map_err(|e| e.to_string())?;
        }
        // If there were fewer distinct domains than lanes, top up from any
        // still-pending URLs (status changed above excludes claimed ones).
        if items.len() < limit {
            let rem = limit - items.len();
            let mut extra: Vec<QueueItem> = Vec::new();
            {
                let (policy, pvals) = policy_where(allow, block, 2);
                let sql = format!(
                    "SELECT url, domain, depth, priority, source FROM (
                         SELECT url, domain, depth, priority, source, rowid AS rid,
                                ROW_NUMBER() OVER (
                                    PARTITION BY domain
                                    ORDER BY priority DESC, rowid ASC
                                ) AS rn
                         FROM crawl_queue
                         WHERE status='pending'{policy}
                     )
                     WHERE rn <= 3
                     ORDER BY priority DESC, rid ASC LIMIT ?1"
                );
                let mut vals: Vec<rusqlite::types::Value> =
                    vec![rusqlite::types::Value::Integer(rem as i64)];
                vals.extend(pvals);
                let mut stmt = tx.prepare(&sql).map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map(rusqlite::params_from_iter(vals.iter()), map_row)
                    .map_err(|e| e.to_string())?;
                for r in rows {
                    extra.push(r.map_err(|e| e.to_string())?);
                }
            }
            for it in &extra {
                tx.execute(
                    "UPDATE crawl_queue SET status='in_progress', attempts=attempts+1, updated_at=?1 WHERE url=?2",
                    params![now_ts(), it.url],
                )
                .map_err(|e| e.to_string())?;
            }
            items.extend(extra);
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(items)
    }

    /// Claim pending items of a specific source only (e.g. one recrawl URL
    /// per light tick so the 24/7 loop refreshes known pages too).
    pub fn queue_claim_source(&mut self, source: &str, limit: usize) -> Result<Vec<QueueItem>, String> {
        self.claim_batch(limit, Some(source))
    }

    /// Source-filtered claim with admin allow/block policy (SQL-level filter).
    pub fn queue_claim_source_policy(
        &mut self,
        source: &str,
        limit: usize,
        allow: &[String],
        block: &[String],
    ) -> Result<Vec<QueueItem>, String> {
        self.claim_batch_policy(limit, Some(source), allow, block)
    }

    pub fn queue_finish(&self, url: &str, success: bool) -> Result<(), String> {
        self.queue_finish_error(url, success, "")
    }

    /// Like `queue_finish`, but records the failure reason so transient
    /// network errors can be retried while dead/blocked pages stay failed.
    pub fn queue_finish_error(&self, url: &str, success: bool, error: &str) -> Result<(), String> {
        let status = if success { "crawled" } else { "failed" };
        let reason: String = error.chars().take(240).collect();
        self.conn
            .execute(
                "UPDATE crawl_queue SET status=?1, updated_at=?2, last_error=?3 WHERE url=?4",
                params![status, now_ts(), reason, url],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Requeue failed URLs whose stored failure looks transient (timeout,
    /// connection reset, 5xx/429 rate limit). Only retries while `attempts <
    /// max_attempts`, and lowers priority so fresh seeds still go first.
    pub fn queue_requeue_retryable(&self, max_attempts: i64, limit: usize) -> usize {
        self.conn
            .execute(
                "UPDATE crawl_queue
                 SET status='pending', priority=priority*0.9, updated_at=?1, last_error=''
                 WHERE rowid IN (
                     SELECT rowid FROM crawl_queue
                     WHERE status='failed' AND attempts < ?2 AND (
                         last_error LIKE '%timeout%' OR last_error LIKE '%timed out%'
                         OR last_error LIKE '%error sending request%'
                         OR last_error LIKE '%error following redirect%'
                         OR last_error LIKE '%connection%' OR last_error LIKE '%reset%'
                         OR last_error LIKE '%HTTP 5%' OR last_error LIKE '%429%'
                         OR last_error LIKE '%503%' OR last_error LIKE '%rate-limited%'
                         OR last_error LIKE '%dns%'
                     )
                     ORDER BY updated_at ASC LIMIT ?3
                 )",
                params![now_ts(), max_attempts, limit as i64],
            )
            .unwrap_or(0)
    }

    pub fn queue_counts(&self) -> QueueCounts {
        let mut c = QueueCounts::default();
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT status, COUNT(*) FROM crawl_queue GROUP BY status")
        else {
            return c;
        };
        if let Ok(rows) = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize))
        }) {
            for r in rows.flatten() {
                match r.0.as_str() {
                    "pending" => c.pending = r.1,
                    "crawled" => c.crawled = r.1,
                    "failed" => c.failed = r.1,
                    "in_progress" => c.in_progress = r.1,
                    _ => {}
                }
            }
        }
        c
    }

    /// Record a URL in the persistent seen-ledger. Returns true the first
    /// time the URL is seen (false on repeats), and refreshes `last_seen`.
    pub fn seen_mark(&self, url: &str, domain: &str) -> bool {
        let now = now_ts();
        let existed: bool = self
            .conn
            .query_row(
                "SELECT 1 FROM crawl_seen WHERE url=?1",
                params![url],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some();
        if existed {
            let _ = self.conn.execute(
                "UPDATE crawl_seen SET last_seen=?1, visited=visited+1 WHERE url=?2",
                params![now, url],
            );
            false
        } else {
            let _ = self.conn.execute(
                "INSERT OR IGNORE INTO crawl_seen (url, domain, first_seen, last_seen, visited)
                 VALUES (?1, ?2, ?3, ?3, 0)",
                params![url, domain, now],
            );
            true
        }
    }

    pub fn seen_count(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM crawl_seen", [], |r| r.get::<_, i64>(0))
            .map(|n| n as usize)
            .unwrap_or(0)
    }

    pub fn http_cache_get(&self, url: &str) -> Option<HttpCacheEntry> {
        self.conn
            .query_row(
                "SELECT url, etag, last_modified, content_hash, status, fetched_at,
                        next_recrawl_at, change_count
                 FROM http_cache WHERE url=?1",
                params![url],
                |r| {
                    Ok(HttpCacheEntry {
                        url: r.get(0)?,
                        etag: r.get(1)?,
                        last_modified: r.get(2)?,
                        content_hash: r.get(3)?,
                        status: r.get(4)?,
                        fetched_at: r.get(5)?,
                        next_recrawl_at: r.get(6)?,
                        change_count: r.get(7)?,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    /// Store conditional-GET validators + content hash. `changed` controls
    /// whether the change counter is bumped and the adaptive recrawl delay
    /// (unchanged pages back off up to 7 days, changed pages stay fresh).
    pub fn http_cache_put(
        &self,
        url: &str,
        etag: &str,
        last_modified: &str,
        content_hash: i64,
        status: i64,
        changed: bool,
    ) -> HttpCacheEntry {
        let old = self.http_cache_get(url);
        let changes = old.as_ref().map(|o| o.change_count).unwrap_or(0)
            + if changed { 1 } else { 0 };
        let now = now_ts();
        let base_interval = if changes >= 3 { 3600 } else { 6 * 3600 };
        let backoff = if changed {
            base_interval
        } else {
            (base_interval * (1 + changes.min(8))).max(6 * 3600)
        };
        let next = now + backoff.min(7 * 24 * 3600);
        let _ = self.conn.execute(
            "INSERT INTO http_cache (url, etag, last_modified, content_hash, status, fetched_at, next_recrawl_at, change_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(url) DO UPDATE SET
                etag=excluded.etag, last_modified=excluded.last_modified,
                content_hash=excluded.content_hash, status=excluded.status,
                fetched_at=excluded.fetched_at, next_recrawl_at=excluded.next_recrawl_at,
                change_count=excluded.change_count",
            params![url, etag, last_modified, content_hash, status, now, next, changes],
        );
        HttpCacheEntry {
            url: url.to_string(),
            etag: etag.to_string(),
            last_modified: last_modified.to_string(),
            content_hash,
            status,
            fetched_at: now,
            next_recrawl_at: next,
            change_count: changes,
        }
    }

    /// URLs due for recrawl by adaptive schedule (changed pages first).
    pub fn http_due_recrawls(&self, limit: usize) -> Vec<String> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT url FROM http_cache WHERE next_recrawl_at <= ?1
             ORDER BY change_count DESC, next_recrawl_at ASC LIMIT ?2",
        ) else {
            return out;
        };
        if let Ok(rows) = stmt.query_map(params![now_ts(), limit as i64], |r| r.get::<_, String>(0)) {
            out.extend(rows.flatten());
        }
        out
    }

    /// Record one frontier fetch outcome for a domain (Mwmbl seed-domain
    /// productivity): EWMA of new pages per fetch (0.2 weight, ~5-crawl
    /// window) and a consecutive-stale streak that resets on a new page.
    pub fn domain_stat_record(&self, domain: &str, new_pages: usize) -> Result<(), String> {
        let key = domain.trim_start_matches("www.").to_lowercase();
        if key.is_empty() {
            return Ok(());
        }
        let old = self.domain_stats_get(&key).unwrap_or_default();
        let hit = if new_pages > 0 { 1.0 } else { 0.0 };
        let productivity = if old.fetches == 0 {
            hit
        } else {
            old.productivity * 0.8 + hit * 0.2
        };
        let stale_streak = if new_pages > 0 {
            0
        } else {
            old.stale_streak.saturating_add(1)
        };
        self.conn
            .execute(
                "INSERT INTO crawl_domain_stats (domain, fetches, new_pages, stale_streak, productivity, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(domain) DO UPDATE SET
                    fetches=excluded.fetches, new_pages=excluded.new_pages,
                    stale_streak=excluded.stale_streak, productivity=excluded.productivity,
                    updated_at=excluded.updated_at",
                params![
                    key,
                    old.fetches + 1,
                    old.new_pages + new_pages as u64,
                    stale_streak,
                    productivity,
                    now_ts()
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn domain_stats_get(&self, domain: &str) -> Option<DomainStat> {
        let key = domain.trim_start_matches("www.").to_lowercase();
        self.conn
            .query_row(
                "SELECT domain, fetches, new_pages, stale_streak, productivity, updated_at
                 FROM crawl_domain_stats WHERE domain=?1",
                params![key],
                |r| {
                    Ok(DomainStat {
                        domain: r.get(0)?,
                        fetches: r.get::<_, i64>(1)? as u64,
                        new_pages: r.get::<_, i64>(2)? as u64,
                        stale_streak: r.get::<_, i64>(3)? as u32,
                        productivity: r.get(4)?,
                        updated_at: r.get(5)?,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn domain_stats_all(&self) -> std::collections::HashMap<String, DomainStat> {
        let mut out = std::collections::HashMap::new();
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT domain, fetches, new_pages, stale_streak, productivity, updated_at
             FROM crawl_domain_stats",
        ) else {
            return out;
        };
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok(DomainStat {
                domain: r.get(0)?,
                fetches: r.get::<_, i64>(1)? as u64,
                new_pages: r.get::<_, i64>(2)? as u64,
                stale_streak: r.get::<_, i64>(3)? as u32,
                productivity: r.get(4)?,
                updated_at: r.get(5)?,
            })
        }) {
            for stat in rows.flatten() {
                out.insert(stat.domain.clone(), stat);
            }
        }
        out
    }

    /// Domains that produced no new page for `threshold` fetches in a row
    /// recently (24h window so a dry domain can be retried later).
    pub fn stale_domains(&self, threshold: u32) -> std::collections::HashSet<String> {
        let mut out = std::collections::HashSet::new();
        let since = now_ts() - 24 * 3600;
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT domain FROM crawl_domain_stats
             WHERE stale_streak >= ?1 AND updated_at >= ?2",
        ) else {
            return out;
        };
        if let Ok(rows) = stmt.query_map(params![threshold as i64, since], |r| r.get::<_, String>(0))
        {
            for d in rows.flatten() {
                out.insert(d);
            }
        }
        out
    }

    /// List frontier rows for API/debugging.
    pub fn queue_list(&self, status: Option<&str>, limit: usize) -> Vec<QueueItem> {
        if let Some(st) = status {
            let mut out = Vec::new();
            let Ok(mut stmt) = self.conn.prepare(
                "SELECT url, domain, depth, priority, source FROM crawl_queue
                 WHERE status=?1 ORDER BY priority DESC, rowid ASC LIMIT ?2",
            ) else {
                return out;
            };
            let mapped = stmt.query_map(params![st, limit as i64], |row| {
                Ok(QueueItem {
                    url: row.get(0)?,
                    domain: row.get(1)?,
                    depth: row.get(2)?,
                    priority: row.get(3)?,
                    source: row.get(4)?,
                })
            });
            if let Ok(rows) = mapped {
                for r in rows.flatten() {
                    out.push(r);
                }
            }
            return out;
        }
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT url, domain, depth, priority, source FROM crawl_queue
             ORDER BY priority DESC, rowid ASC LIMIT ?1",
        ) else {
            return out;
        };
        let mapped = stmt.query_map(params![limit as i64], |row| {
            Ok(QueueItem {
                url: row.get(0)?,
                domain: row.get(1)?,
                depth: row.get(2)?,
                priority: row.get(3)?,
                source: row.get(4)?,
            })
        });
        if let Ok(rows) = mapped {
            for r in rows.flatten() {
                out.push(r);
            }
        }
        out
    }

    /// Put failed frontier rows back to pending (attempts preserved, priority
    /// slightly lowered so freshly discovered URLs stay ahead).
    pub fn queue_retry_failed(&self) -> usize {
        self.conn
            .execute(
                "UPDATE crawl_queue SET status='pending', priority=priority*0.9, updated_at=?1
                 WHERE status='failed'",
                params![now_ts()],
            )
            .unwrap_or(0)
    }

    /// Clear queue rows older than a given status (housekeeping).
    pub fn queue_clear_status(&self, status: &str) -> usize {
        self.conn
            .execute("DELETE FROM crawl_queue WHERE status=?1", params![status])
            .unwrap_or(0)
    }

    /// Admin add: insert a URL, or reactivate it when `requeue_existing` is
    /// set (in-progress rows keep their state to avoid double-fetching).
    pub fn queue_admin_add(
        &self,
        url: &str,
        domain: &str,
        depth: i64,
        priority: f64,
        source: &str,
        requeue_existing: bool,
    ) -> Result<bool, String> {
        let n = if requeue_existing {
            self.conn
                .execute(
                    "INSERT INTO crawl_queue (url, domain, depth, priority, status, attempts, source, updated_at)
                     VALUES (?1, ?2, ?3, ?4, 'pending', 0, ?5, ?6)
                     ON CONFLICT(url) DO UPDATE SET
                        priority=excluded.priority,
                        depth=excluded.depth,
                        source=excluded.source,
                        attempts=0,
                        last_error='',
                        updated_at=excluded.updated_at,
                        status=CASE WHEN crawl_queue.status='in_progress'
                                    THEN 'in_progress' ELSE 'pending' END",
                    params![url, domain, depth, priority, source, now_ts()],
                )
                .map_err(|e| e.to_string())?
        } else {
            self.conn
                .execute(
                    "INSERT OR IGNORE INTO crawl_queue (url, domain, depth, priority, status, attempts, source, updated_at)
                     VALUES (?1, ?2, ?3, ?4, 'pending', 0, ?5, ?6)",
                    params![url, domain, depth, priority, source, now_ts()],
                )
                .map_err(|e| e.to_string())?
        };
        Ok(n > 0)
    }

    /// Requeue one URL from any non-in-progress state with attempts reset.
    pub fn queue_requeue_url(&self, url: &str) -> bool {
        self.conn
            .execute(
                "UPDATE crawl_queue
                 SET status='pending', attempts=0, last_error='', updated_at=?1
                 WHERE url=?2 AND status != 'in_progress'",
                params![now_ts(), url],
            )
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    pub fn queue_set_priority(&self, url: &str, priority: f64) -> bool {
        self.conn
            .execute(
                "UPDATE crawl_queue SET priority=?1, updated_at=?2 WHERE url=?3",
                params![priority, now_ts(), url],
            )
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    pub fn queue_boost(&self, url: &str, delta: f64) -> bool {
        self.conn
            .execute(
                "UPDATE crawl_queue SET priority=priority+?1, updated_at=?2 WHERE url=?3",
                params![delta, now_ts(), url],
            )
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    pub fn queue_set_depth(&self, url: &str, depth: i64) -> bool {
        self.conn
            .execute(
                "UPDATE crawl_queue SET depth=?1, updated_at=?2 WHERE url=?3",
                params![depth, now_ts(), url],
            )
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    pub fn queue_delete_url(&self, url: &str) -> bool {
        self.conn
            .execute("DELETE FROM crawl_queue WHERE url=?1", params![url])
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    /// Delete queue rows for a domain (optionally only rows in one status).
    pub fn queue_delete_domain(&self, domain: &str, status: Option<&str>) -> usize {
        let base = crate::crawl_admin::normalize_domain_pattern(domain);
        if base.is_empty() {
            return 0;
        }
        let pattern = format!("%.{base}");
        match status {
            Some(st) if !st.is_empty() => self
                .conn
                .execute(
                    "DELETE FROM crawl_queue WHERE (domain=?1 OR domain LIKE ?2) AND status=?3",
                    params![base, pattern, st],
                )
                .unwrap_or(0),
            _ => self
                .conn
                .execute(
                    "DELETE FROM crawl_queue WHERE domain=?1 OR domain LIKE ?2",
                    params![base, pattern],
                )
                .unwrap_or(0),
        }
    }

    /// Requeue every failed/crawled row for a domain/subdomains.
    pub fn queue_requeue_domain(&self, domain: &str, priority: Option<f64>) -> usize {
        let base = crate::crawl_admin::normalize_domain_pattern(domain);
        if base.is_empty() {
            return 0;
        }
        let pattern = format!("%.{base}");
        let now = now_ts();
        match priority {
            Some(p) => self
                .conn
                .execute(
                    "UPDATE crawl_queue SET status='pending', attempts=0, last_error='', priority=?1, updated_at=?2
                     WHERE (domain=?3 OR domain LIKE ?4) AND status IN ('failed','crawled')",
                    params![p, now, base, pattern],
                )
                .unwrap_or(0),
            None => self
                .conn
                .execute(
                    "UPDATE crawl_queue SET status='pending', attempts=0, last_error='', updated_at=?1
                     WHERE (domain=?2 OR domain LIKE ?3) AND status IN ('failed','crawled')",
                    params![now, base, pattern],
                )
                .unwrap_or(0),
        }
    }

    /// Frontier rows grouped by (status, source), largest first.
    pub fn queue_status_sources(&self) -> Vec<(String, String, usize)> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT status, source, COUNT(*) FROM crawl_queue
             GROUP BY status, source ORDER BY COUNT(*) DESC",
        ) else {
            return out;
        };
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? as usize,
            ))
        }) {
            for r in rows.flatten() {
                out.push(r);
            }
        }
        out
    }

    /// Top domains in the frontier with (pending, in_progress, failed, crawled).
    pub fn queue_top_domains(&self, limit: usize) -> Vec<(String, usize, usize, usize, usize)> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT domain,
                    SUM(CASE WHEN status='pending' THEN 1 ELSE 0 END),
                    SUM(CASE WHEN status='in_progress' THEN 1 ELSE 0 END),
                    SUM(CASE WHEN status='failed' THEN 1 ELSE 0 END),
                    SUM(CASE WHEN status='crawled' THEN 1 ELSE 0 END)
             FROM crawl_queue GROUP BY domain
             ORDER BY SUM(CASE WHEN status='pending' THEN 1 ELSE 0 END) DESC, COUNT(*) DESC
             LIMIT ?1",
        ) else {
            return out;
        };
        if let Ok(rows) = stmt.query_map(params![limit as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)? as usize,
                r.get::<_, i64>(2)? as usize,
                r.get::<_, i64>(3)? as usize,
                r.get::<_, i64>(4)? as usize,
            ))
        }) {
            for r in rows.flatten() {
                out.push(r);
            }
        }
        out
    }

    fn queue_where(f: &QueueFilter) -> (String, Vec<rusqlite::types::Value>) {
        let mut clauses: Vec<String> = Vec::new();
        let mut vals: Vec<String> = Vec::new();
        if let Some(st) = f.status.as_deref().filter(|s| !s.is_empty() && *s != "all") {
            clauses.push("status=?".into());
            vals.push(st.to_string());
        }
        if let Some(src) = f.source.as_deref().filter(|s| !s.is_empty() && *s != "all") {
            clauses.push("source=?".into());
            vals.push(src.to_string());
        }
        if let Some(dom) = f.domain.as_deref().map(|d| d.trim().to_lowercase()).filter(|d| !d.is_empty()) {
            clauses.push("(domain=? OR domain LIKE ?)".into());
            vals.push(dom.trim_start_matches("www.").to_string());
            vals.push(format!("%.{}", dom.trim_start_matches("www.")));
        }
        if let Some(q) = f.q.as_deref().map(|q| q.trim().to_string()).filter(|q| !q.is_empty()) {
            clauses.push("(url LIKE ? OR domain LIKE ? OR source LIKE ? OR last_error LIKE ?)".into());
            let like = format!("%{q}%");
            for _ in 0..4 {
                vals.push(like.clone());
            }
        }
        let sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        // Convert to numbered placeholders ?1..?N for the dynamic queries.
        let mut idx = 1usize;
        let mut numbered = String::new();
        let mut out_vals: Vec<rusqlite::types::Value> = Vec::new();
        let mut chars = sql.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '?' {
                numbered.push_str(&format!("?{idx}"));
                idx += 1;
            } else {
                numbered.push(c);
            }
        }
        for v in vals {
            out_vals.push(rusqlite::types::Value::Text(v));
        }
        (numbered, out_vals)
    }

    /// Filtered/paginated frontier explorer used by API, CLI and TUI.
    pub fn queue_search(&self, f: &QueueFilter) -> (usize, Vec<QueueRow>) {
        let (where_sql, vals) = Self::queue_where(f);
        let total: usize = self
            .conn
            .query_row(
                &format!("SELECT COUNT(*) FROM crawl_queue{where_sql}"),
                rusqlite::params_from_iter(vals.iter()),
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n as usize)
            .unwrap_or(0);
        let order = match f.sort.as_deref().unwrap_or("priority") {
            "updated" => "updated_at DESC, priority DESC",
            "attempts" => "attempts DESC, priority DESC",
            "url" => "url ASC",
            "domain" => "domain ASC, priority DESC",
            _ => "priority DESC, updated_at DESC, url ASC",
        };
        let limit = f.limit.max(1).min(10_000);
        let offset = f.offset;
        let sql = format!(
            "SELECT url, domain, depth, priority, status, attempts, source, updated_at, last_error
             FROM crawl_queue{where_sql}
             ORDER BY {order} LIMIT ?{} OFFSET ?{}",
            vals.len() + 1,
            vals.len() + 2
        );
        let mut all_vals = vals;
        all_vals.push(rusqlite::types::Value::Integer(limit as i64));
        all_vals.push(rusqlite::types::Value::Integer(offset as i64));
        let mut rows_out = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(&sql) {
            if let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(all_vals.iter()), |r| {
                Ok(QueueRow {
                    url: r.get(0)?,
                    domain: r.get(1)?,
                    depth: r.get(2)?,
                    priority: r.get(3)?,
                    status: r.get(4)?,
                    attempts: r.get(5)?,
                    source: r.get(6)?,
                    updated_at: r.get(7)?,
                    last_error: r.get(8)?,
                })
            }) {
                for r in rows.flatten() {
                    rows_out.push(r);
                }
            }
        }
        (total, rows_out)
    }

    pub fn queue_row(&self, url: &str) -> Option<QueueRow> {
        let (_, rows) = self.queue_search(&QueueFilter {
            q: Some(url.to_string()),
            limit: 50,
            ..Default::default()
        });
        rows.into_iter().find(|r| r.url == url)
    }

    /// `(rows, due_soon)` counts from the adaptive HTTP cache.
    pub fn http_cache_stats(&self) -> (usize, usize) {
        let count = self
            .conn
            .query_row("SELECT COUNT(*) FROM http_cache", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize;
        let due = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM http_cache WHERE next_recrawl_at <= ?1",
                params![now_ts()],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0) as usize;
        (count, due)
    }

    /// Remove a domain's documents from the SQLite docs mirror (paired with
    /// rewriting docs.json + rebuilding the in-memory index in the server).
    pub fn delete_docs_domain(&self, domain: &str) -> usize {
        let base = crate::crawl_admin::normalize_domain_pattern(domain);
        if base.is_empty() {
            return 0;
        }
        self.conn
            .execute(
                "DELETE FROM docs WHERE domain=?1 OR domain LIKE ?2 OR domain=?3 OR domain LIKE ?4",
                params![base, format!("%.{base}"), format!("www.{base}"), format!("%.www.{base}")],
            )
            .unwrap_or(0)
    }

    /// Append a crawl-management audit record (caller supplies actor/action).
    pub fn audit_log(&self, actor: &str, action: &str, detail: &str) {
        let _ = self.conn.execute(
            "INSERT INTO crawl_audit (ts, actor, action, detail) VALUES (?1, ?2, ?3, ?4)",
            params![
                now_ts(),
                actor.chars().take(80).collect::<String>(),
                action.chars().take(80).collect::<String>(),
                detail.chars().take(500).collect::<String>(),
            ],
        );
    }

    pub fn audit_recent(&self, limit: usize) -> Vec<AuditEntry> {
        let mut out = Vec::new();
        let lim = limit.max(1).min(crate::crawl_admin::AUDIT_LIMIT_MAX) as i64;
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, ts, actor, action, detail FROM crawl_audit
             ORDER BY id DESC LIMIT ?1",
        ) else {
            return out;
        };
        if let Ok(rows) = stmt.query_map(params![lim], |r| {
            Ok(AuditEntry {
                id: r.get(0)?,
                ts: r.get(1)?,
                actor: r.get(2)?,
                action: r.get(3)?,
                detail: r.get(4)?,
            })
        }) {
            for r in rows.flatten() {
                out.push(r);
            }
        }
        out
    }

    // ---- lexicon / search telemetry ------------------------------------

    pub fn vocabulary_count(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM vocabulary", [], |r| r.get::<_, i64>(0))
            .map(|n| n as usize)
            .unwrap_or(0)
    }

    pub fn edge_count(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM term_edges", [], |r| r.get::<_, i64>(0))
            .map(|n| n as usize)
            .unwrap_or(0)
    }

    pub fn term_info(
        &self,
        term: &str,
    ) -> Result<Option<(u32, u32, Vec<(String, f64, u32)>)>, String> {
        let vocab: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT df, cf FROM vocabulary WHERE term=?1",
                params![term],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let mut related = Vec::new();
        let mut stmt = self
            .conn
            .prepare("SELECT related, weight, cooc FROM term_edges WHERE term=?1 ORDER BY weight DESC, cooc DESC LIMIT 12")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![term], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?, r.get::<_, i64>(2)? as u32))
            })
            .map_err(|e| e.to_string())?;
        for r in rows {
            related.push(r.map_err(|e| e.to_string())?);
        }
        match vocab {
            Some((df, cf)) => Ok(Some((df as u32, cf as u32, related))),
            None if !related.is_empty() => Ok(Some((0, 0, related))),
            None => Ok(None),
        }
    }

    // ------------------------------------------------------------------
    // Accounts, sessions, AI threads, notebooks and per-user analytics
    // ------------------------------------------------------------------

    pub fn create_user(
        &self,
        username: &str,
        display_name: &str,
        email: &str,
        salt: &str,
        pass_hash: &str,
    ) -> Result<User, String> {
        let exists: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM users WHERE username=?1",
                params![username],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if exists.is_some() {
            return Err("نام کاربری قبلاً ثبت شده است.".into());
        }
        let now = now_ts();
        self.conn
            .execute(
                "INSERT INTO users (username, display_name, email, pass_hash, salt, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![username, display_name, email, pass_hash, salt, now],
            )
            .map_err(|e| e.to_string())?;
        let id = self.conn.last_insert_rowid();
        Ok(User {
            id,
            username: username.to_string(),
            display_name: display_name.to_string(),
            email: email.to_string(),
            created_at: now,
        })
    }

    pub fn find_user_auth(&self, username: &str) -> Option<UserAuth> {
        self.conn
            .query_row(
                "SELECT id, username, display_name, email, created_at, salt, pass_hash
                 FROM users WHERE username=?1",
                params![username],
                |r| {
                    Ok(UserAuth {
                        user: row_to_user(r)?,
                        salt: r.get(5)?,
                        pass_hash: r.get(6)?,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn user_by_id(&self, id: i64) -> Option<User> {
        self.conn
            .query_row(
                "SELECT id, username, display_name, email, created_at FROM users WHERE id=?1",
                params![id],
                row_to_user,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn update_user(&self, id: i64, display_name: &str, email: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE users SET display_name=?2, email=?3 WHERE id=?1",
                params![id, display_name, email],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn create_session(&self, token: &str, user_id: i64, ttl_secs: i64) {
        let now = now_ts();
        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO sessions (token, user_id, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![token, user_id, now, now + ttl_secs],
        );
    }

    pub fn user_by_session(&self, token: &str) -> Option<User> {
        let now = now_ts();
        self.conn
            .query_row(
                "SELECT u.id, u.username, u.display_name, u.email, u.created_at
                 FROM sessions s JOIN users u ON u.id = s.user_id
                 WHERE s.token=?1 AND s.expires_at > ?2",
                params![token, now],
                row_to_user,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn delete_session(&self, token: &str) {
        let _ = self
            .conn
            .execute("DELETE FROM sessions WHERE token=?1", params![token]);
    }

    pub fn log_user_search(&self, user_key: &str, query: &str) {
        let q = query.trim();
        if q.is_empty() || user_key.is_empty() {
            return;
        }
        // Collapse rapid duplicates (e.g. AI news prefetch + main search call
        // or pagination) into a single history entry.
        let now = now_ts();
        let recent_dup: Option<(String, i64)> = self
            .conn
            .query_row(
                "SELECT query, ts FROM user_searches WHERE user_key=?1 ORDER BY ts DESC, id DESC LIMIT 1",
                params![user_key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        if let Some((last_q, last_ts)) = recent_dup {
            if last_q == q && now - last_ts < 120 {
                return;
            }
        }
        let _ = self.conn.execute(
            "INSERT INTO user_searches (user_key, query, ts) VALUES (?1, ?2, ?3)",
            params![user_key, q, now],
        );
        // Keep the per-user log bounded.
        let _ = self.conn.execute(
            "DELETE FROM user_searches WHERE user_key=?1 AND id NOT IN (
                SELECT id FROM user_searches WHERE user_key=?1 ORDER BY ts DESC LIMIT 200
             )",
            params![user_key],
        );
    }

    /// Remove one query (or all queries when `query` is None) from a user's
    /// or guest's search history.
    pub fn delete_user_search(&self, user_key: &str, query: Option<&str>) {
        if user_key.is_empty() {
            return;
        }
        match query.map(|q| q.trim()).filter(|q| !q.is_empty()) {
            Some(q) => {
                let _ = self.conn.execute(
                    "DELETE FROM user_searches WHERE user_key=?1 AND query=?2",
                    params![user_key, q],
                );
            }
            None => {
                let _ = self.conn.execute(
                    "DELETE FROM user_searches WHERE user_key=?1",
                    params![user_key],
                );
            }
        }
    }

    pub fn recent_user_searches(&self, user_key: &str, limit: usize) -> Vec<String> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT query FROM user_searches WHERE user_key=?1 ORDER BY ts DESC, id DESC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![user_key, limit as i64], |r| r.get::<_, String>(0))
        else {
            return Vec::new();
        };
        let mut out: Vec<String> = Vec::new();
        for q in rows.flatten() {
            if !out.contains(&q) {
                out.push(q);
            }
        }
        out
    }

    pub fn create_thread(&self, user_key: &str, title: &str, mode: &str) -> Result<i64, String> {
        let now = now_ts();
        let title = title.trim();
        self.conn
            .execute(
                "INSERT INTO threads (user_key, title, mode, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?4)",
                params![user_key, title, mode, now],
            )
            .map_err(|e| e.to_string())?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_threads(&self, user_key: &str, limit: usize) -> Vec<Thread> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT t.id, t.user_key, t.title, t.mode, t.created_at, t.updated_at,
                    (SELECT COUNT(*) FROM chat_messages m WHERE m.thread_id = t.id)
             FROM threads t WHERE t.user_key=?1
             ORDER BY t.updated_at DESC, t.id DESC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![user_key, limit as i64], row_to_thread) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn get_thread(&self, id: i64, user_key: &str) -> Option<Thread> {
        self.conn
            .query_row(
                "SELECT t.id, t.user_key, t.title, t.mode, t.created_at, t.updated_at,
                        (SELECT COUNT(*) FROM chat_messages m WHERE m.thread_id = t.id)
                 FROM threads t WHERE t.id=?1 AND t.user_key=?2",
                params![id, user_key],
                row_to_thread,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn touch_thread(&self, id: i64, user_key: &str, title: Option<&str>) {
        let now = now_ts();
        match title {
            Some(t) if !t.trim().is_empty() => {
                let _ = self.conn.execute(
                    "UPDATE threads SET updated_at=?3, title=CASE WHEN title='' THEN ?4 ELSE title END
                     WHERE id=?1 AND user_key=?2",
                    params![id, user_key, now, t.trim()],
                );
            }
            _ => {
                let _ = self.conn.execute(
                    "UPDATE threads SET updated_at=?3 WHERE id=?1 AND user_key=?2",
                    params![id, user_key, now],
                );
            }
        }
    }

    pub fn rename_thread(&self, id: i64, user_key: &str, title: &str) -> bool {
        self.conn
            .execute(
                "UPDATE threads SET title=?3, updated_at=?4 WHERE id=?1 AND user_key=?2",
                params![id, user_key, title.trim(), now_ts()],
            )
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    pub fn delete_thread(&self, id: i64, user_key: &str) -> bool {
        let owned: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM threads WHERE id=?1 AND user_key=?2",
                params![id, user_key],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        if owned.is_none() {
            return false;
        }
        let _ = self
            .conn
            .execute("DELETE FROM chat_messages WHERE thread_id=?1", params![id]);
        let _ = self.conn.execute(
            "DELETE FROM message_feedback WHERE message_id NOT IN (SELECT id FROM chat_messages)",
            [],
        );
        self.conn
            .execute("DELETE FROM threads WHERE id=?1", params![id])
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    pub fn add_message(
        &self,
        thread_id: i64,
        role: &str,
        content: &str,
        sources_json: &str,
    ) -> Result<i64, String> {
        self.conn
            .execute(
                "INSERT INTO chat_messages (thread_id, role, content, sources_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![thread_id, role, content, sources_json, now_ts()],
            )
            .map_err(|e| e.to_string())?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_messages(&self, thread_id: i64) -> Vec<ChatMessage> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, thread_id, role, content, sources_json, created_at
             FROM chat_messages WHERE thread_id=?1 ORDER BY id ASC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![thread_id], |r| {
            Ok(ChatMessage {
                id: r.get(0)?,
                thread_id: r.get(1)?,
                role: r.get(2)?,
                content: r.get(3)?,
                sources_json: r.get(4)?,
                created_at: r.get(5)?,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    /// Record thumbs up/down feedback for a message owned by `user_key`.
    pub fn set_message_feedback(&self, message_id: i64, user_key: &str, value: i64) -> bool {
        let owned: Option<i64> = self
            .conn
            .query_row(
                "SELECT m.id FROM chat_messages m JOIN threads t ON t.id = m.thread_id
                 WHERE m.id=?1 AND t.user_key=?2",
                params![message_id, user_key],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        if owned.is_none() {
            return false;
        }
        self.conn
            .execute(
                "INSERT OR REPLACE INTO message_feedback (message_id, user_key, value)
                 VALUES (?1, ?2, ?3)",
                params![message_id, user_key, value],
            )
            .is_ok()
    }

    pub fn create_notebook(&self, user_key: &str, title: &str) -> Result<i64, String> {
        let title = title.trim();
        if title.is_empty() {
            return Err("عنوان دفترچه نمی‌تواند خالی باشد.".into());
        }
        self.conn
            .execute(
                "INSERT INTO notebooks (user_key, title, created_at) VALUES (?1, ?2, ?3)",
                params![user_key, title, now_ts()],
            )
            .map_err(|e| e.to_string())?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_notebooks(&self, user_key: &str) -> Vec<Notebook> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, user_key, title, created_at FROM notebooks
             WHERE user_key=?1 ORDER BY created_at DESC, id DESC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![user_key], |r| {
            Ok(Notebook {
                id: r.get(0)?,
                user_key: r.get(1)?,
                title: r.get(2)?,
                created_at: r.get(3)?,
                notes: Vec::new(),
            })
        }) else {
            return Vec::new();
        };
        let mut books: Vec<Notebook> = rows.flatten().collect();
        for b in books.iter_mut() {
            b.notes = self.list_notes(b.id);
        }
        books
    }

    pub fn list_notes(&self, notebook_id: i64) -> Vec<NotebookNote> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, notebook_id, content, created_at FROM notebook_notes
             WHERE notebook_id=?1 ORDER BY id DESC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![notebook_id], |r| {
            Ok(NotebookNote {
                id: r.get(0)?,
                notebook_id: r.get(1)?,
                content: r.get(2)?,
                created_at: r.get(3)?,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn delete_notebook(&self, id: i64, user_key: &str) -> bool {
        let owned: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM notebooks WHERE id=?1 AND user_key=?2",
                params![id, user_key],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        if owned.is_none() {
            return false;
        }
        let _ = self
            .conn
            .execute("DELETE FROM notebook_notes WHERE notebook_id=?1", params![id]);
        self.conn
            .execute("DELETE FROM notebooks WHERE id=?1", params![id])
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    pub fn add_note(&self, notebook_id: i64, user_key: &str, content: &str) -> Result<i64, String> {
        let owned: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM notebooks WHERE id=?1 AND user_key=?2",
                params![notebook_id, user_key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if owned.is_none() {
            return Err("دفترچه پیدا نشد.".into());
        }
        if content.trim().is_empty() {
            return Err("یادداشت خالی است.".into());
        }
        self.conn
            .execute(
                "INSERT INTO notebook_notes (notebook_id, content, created_at) VALUES (?1, ?2, ?3)",
                params![notebook_id, content.trim(), now_ts()],
            )
            .map_err(|e| e.to_string())?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn delete_note(&self, note_id: i64, user_key: &str) -> bool {
        self.conn
            .execute(
                "DELETE FROM notebook_notes WHERE id=?1 AND notebook_id IN
                    (SELECT id FROM notebooks WHERE user_key=?2)",
                params![note_id, user_key],
            )
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    pub fn user_stats(&self, user_key: &str) -> UserStats {
        let count = |sql: &str| -> i64 {
            self.conn
                .query_row(sql, params![user_key], |r| r.get(0))
                .unwrap_or(0)
        };
        UserStats {
            threads: count("SELECT COUNT(*) FROM threads WHERE user_key=?1"),
            messages: count(
                "SELECT COUNT(*) FROM chat_messages m JOIN threads t ON t.id=m.thread_id
                 WHERE t.user_key=?1",
            ),
            notebooks: count("SELECT COUNT(*) FROM notebooks WHERE user_key=?1"),
            searches: count("SELECT COUNT(*) FROM user_searches WHERE user_key=?1"),
        }
    }

    /// Upsert a model discovered by the finder-helper agent.
    pub fn finder_upsert_model(&self, id: &str, owned_by: &str, source: &str, now: i64) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO finder_models (id, owned_by, source, first_seen, last_seen)
                 VALUES (?1, ?2, ?3, ?4, ?4)
                 ON CONFLICT(id) DO UPDATE SET
                    owned_by=excluded.owned_by,
                    source=excluded.source,
                    last_seen=excluded.last_seen",
                params![id, owned_by, source, now],
            )
            .map(|_| ())
            .map_err(|e| format!("finder model upsert: {e}"))
    }

    /// Persist one benchmark result; keep a bounded history per model.
    pub fn finder_record_benchmark(&self, b: &FinderBenchmarkRow) -> Result<i64, String> {
        self.conn
            .execute(
                "INSERT INTO finder_benchmarks (model, ok, latency_ms, score, response_chars, error, tested_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    b.model,
                    if b.ok { 1 } else { 0 },
                    b.latency_ms,
                    b.score,
                    b.response_chars,
                    b.error,
                    b.tested_at
                ],
            )
            .map_err(|e| format!("finder benchmark insert: {e}"))?;
        let id = self.conn.last_insert_rowid();
        // Bound history so the DB does not grow forever.
        let _ = self.conn.execute(
            "DELETE FROM finder_benchmarks WHERE id NOT IN (
                SELECT id FROM finder_benchmarks ORDER BY tested_at DESC, id DESC LIMIT 500
            )",
            [],
        );
        Ok(id)
    }

    pub fn finder_set_suggestion(
        &self,
        role: &str,
        model: &str,
        score: f64,
        reason: &str,
        now: i64,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO finder_suggestions (role, model, score, reason, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(role) DO UPDATE SET
                    model=excluded.model,
                    score=excluded.score,
                    reason=excluded.reason,
                    updated_at=excluded.updated_at",
                params![role, model, score, reason, now],
            )
            .map(|_| ())
            .map_err(|e| format!("finder suggestion upsert: {e}"))
    }

    pub fn finder_models(&self, limit: usize) -> Vec<FinderModelRow> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, owned_by, source, first_seen, last_seen FROM finder_models
             ORDER BY last_seen DESC, id ASC LIMIT ?1",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![limit as i64], |r| {
            Ok(FinderModelRow {
                id: r.get(0)?,
                owned_by: r.get(1)?,
                source: r.get(2)?,
                first_seen: r.get(3)?,
                last_seen: r.get(4)?,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn finder_benchmarks(&self, limit: usize) -> Vec<FinderBenchmarkRow> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, model, ok, latency_ms, score, response_chars, error, tested_at
             FROM finder_benchmarks ORDER BY tested_at DESC, id DESC LIMIT ?1",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![limit as i64], |r| {
            Ok(FinderBenchmarkRow {
                id: r.get(0)?,
                model: r.get(1)?,
                ok: r.get::<_, i64>(2)? != 0,
                latency_ms: r.get(3)?,
                score: r.get(4)?,
                response_chars: r.get(5)?,
                error: r.get(6)?,
                tested_at: r.get(7)?,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn finder_suggestions(&self) -> Vec<FinderSuggestionRow> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT role, model, score, reason, updated_at FROM finder_suggestions
             ORDER BY role ASC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map([], |r| {
            Ok(FinderSuggestionRow {
                role: r.get(0)?,
                model: r.get(1)?,
                score: r.get(2)?,
                reason: r.get(3)?,
                updated_at: r.get(4)?,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn get_ai_cache(&self, query_key: &str) -> Option<(String, String)> {
        self.conn
            .query_row(
                "SELECT answer, sources_json FROM ai_cache WHERE query_key=?1",
                params![query_key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn put_ai_cache(&self, query_key: &str, answer: &str, sources_json: &str) {
        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO ai_cache (query_key, answer, sources_json, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![query_key, answer, sources_json, now_ts()],
        );
    }

    /// Remove one cached value (e.g. the per-query rescue cooldown when the
    /// user explicitly asks the agent to improve a disliked result page).
    pub fn delete_ai_cache(&self, query_key: &str) {
        let _ = self
            .conn
            .execute("DELETE FROM ai_cache WHERE query_key=?1", params![query_key]);
    }

    /// Clear every AI Overview, AI-sort assessment and rescue-cooldown row.
    /// Returns the number of removed rows.
    pub fn clear_ai_cache(&self) -> usize {
        self.conn
            .execute("DELETE FROM ai_cache", [])
            .map(|n| n)
            .unwrap_or(0)
    }

    /// Number of rows currently stored in `ai_cache` (overview answers,
    /// AI-sort assessments and rescue cooldowns).
    pub fn ai_cache_count(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM ai_cache", [], |r| r.get::<_, i64>(0))
            .map(|n| n.max(0) as usize)
            .unwrap_or(0)
    }

    /// Recent under-served queries with at most `max_hits` hits in the last
    /// week, newest first. Used by the result-quality agent to find queries
    /// whose result page needs external crawl/index improvement.
    pub fn weak_queries(&self, limit: usize, max_hits: usize) -> Vec<String> {
        let since = now_ts() - 7 * 24 * 3600;
        // Inspect only the newest row of each query (by rowid, so same-second
        // logs resolve chronologically): a query later improved by a
        // rescue/crawl no longer counts as weak.
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT query, hits FROM search_log
             WHERE id IN (
                 SELECT MAX(id) FROM search_log
                 WHERE ts >= ?1 AND length(query) >= 2
                 GROUP BY query
             ) AND hits <= ?2
             ORDER BY ts DESC, id DESC LIMIT ?3",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(
            params![since, max_hits as i64, limit as i64],
            |r| r.get::<_, String>(0),
        ) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn log_search(&self, query: &str, hits: usize) {
        let q = query.trim();
        if q.is_empty() {
            return;
        }
        let _ = self.conn.execute(
            "INSERT INTO search_log (query, hits, ts) VALUES (?1, ?2, ?3)",
            params![q, hits as i64, now_ts()],
        );
    }

    /// Recent under-served queries (zero or one hit) — demand signals for
    /// gap-driven frontier seeding (crawl outward where the index lacks
    /// content, like Mwmbl's seed crawls from pages the index did not cover).
    pub fn gap_queries(&self, limit: usize) -> Vec<String> {
        let since = now_ts() - 7 * 24 * 3600;
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT query, MIN(hits) AS h, MAX(ts) AS latest FROM search_log
             WHERE ts >= ?1 AND hits <= 1 AND length(query) >= 2
             GROUP BY query ORDER BY latest DESC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![since, limit as i64], |r| r.get::<_, String>(0))
        else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn popular_queries(&self, limit: usize) -> Vec<String> {
        let since = now_ts() - 7 * 24 * 3600;
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT query, COUNT(*) AS c, MAX(ts) AS latest FROM search_log
             WHERE ts >= ?1 AND length(query) >= 2
             GROUP BY query ORDER BY c DESC, latest DESC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![since, limit as i64], |r| r.get::<_, String>(0))
        else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    #[cfg(test)]
    pub fn queue_status(&self, url: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT status FROM crawl_queue WHERE url=?1",
                params![url],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(id: usize, url: &str) -> Doc {
        Doc {
            id,
            url: url.to_string(),
            domain: "example.com".to_string(),
            title: "تست".to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: "متن آزمایشی".to_string(),
            lang: "fa".to_string(),
            published_at: String::new(),
            outlinks: vec!["https://other.example/".to_string()],
            unsafe_flag: false,
        }
    }

    #[test]
    fn queue_suggest_reactivates_and_prioritizes() {
        let store = Store::open_in_memory().unwrap();
        assert!(store.queue_suggest("https://example.ir/a", "example.ir", 950.0).unwrap());
        let rows = store.queue_list(Some("pending"), 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].source, "user-suggest");
        assert_eq!(rows[0].priority, 950.0);
        // Recrawled suggestion is reactivated as pending with high priority.
        let _ = store.queue_finish("https://example.ir/a", true);
        assert!(store.queue_suggest("https://example.ir/a", "example.ir", 950.0).unwrap());
        let rows = store.queue_list(Some("pending"), 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].priority, 950.0);
    }

    #[test]
    fn docs_unsafe_flag_persists_and_can_be_tagged() {
        let mut store = Store::open_in_memory().unwrap();
        let mut d0 = mk(0, "https://example.com/safe");
        let d1 = mk(1, "https://example.com/unsafe");
        d0.unsafe_flag = true;
        store.sync_docs(&[d0, d1]).unwrap();
        let loaded = store.load_docs().unwrap();
        assert_eq!(loaded.len(), 2);
        let by_url = |u: &str| loaded.iter().find(|d| d.url == u).unwrap().unsafe_flag;
        assert!(by_url("https://example.com/safe"));
        assert!(!by_url("https://example.com/unsafe"));
        assert_eq!(store.unsafe_doc_count(), 1);
        let n = store
            .mark_docs_unsafe(&["https://example.com/unsafe".to_string()])
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(store.unsafe_doc_count(), 2);
        let loaded2 = store.load_docs().unwrap();
        assert!(loaded2
            .iter()
            .find(|d| d.url == "https://example.com/unsafe")
            .unwrap()
            .unsafe_flag);
    }

    #[test]
    fn domain_stats_track_productivity_and_stale_streak() {
        let store = Store::open_in_memory().unwrap();
        store.domain_stat_record("www.Example.ir", 1).unwrap();
        let s = store.domain_stats_get("example.ir").unwrap();
        assert_eq!(s.fetches, 1);
        assert_eq!(s.new_pages, 1);
        assert_eq!(s.stale_streak, 0);
        assert_eq!(s.productivity, 1.0);
        // Five dry fetches lower productivity and build a stale streak.
        for _ in 0..5 {
            store.domain_stat_record("example.ir", 0).unwrap();
        }
        let s = store.domain_stats_get("example.ir").unwrap();
        assert_eq!(s.fetches, 6);
        assert_eq!(s.stale_streak, 5);
        assert!(s.productivity < 0.5);
        assert!(store.stale_domains(5).contains("example.ir"));
        assert!(!store.stale_domains(6).contains("example.ir"));
        // A new page resets the stale streak and raises productivity.
        store.domain_stat_record("example.ir", 1).unwrap();
        let s = store.domain_stats_get("example.ir").unwrap();
        assert_eq!(s.stale_streak, 0);
        assert!(s.productivity > 0.3);
        assert!(store.stale_domains(5).is_empty());
        assert!(store.domain_stats_all().contains_key("example.ir"));
    }

    #[test]
    fn roundtrip_docs_model_queue_and_log() {
        let mut store = Store::open_in_memory().unwrap();
        let docs = vec![mk(0, "https://example.com/a"), mk(1, "https://example.com/b")];
        store.sync_docs(&docs).unwrap();
        let got = store.load_docs().unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].outlinks.len(), 1);
        // Full replace keeps ids/urls in sync.
        store.sync_docs(&docs[..1]).unwrap();
        assert_eq!(store.load_docs().unwrap().len(), 1);

        let model = crate::learn::learn_from_docs(&docs);
        store.save_model(&model).unwrap();
        assert_eq!(store.vocabulary_count(), model.vocab_len());
        assert_eq!(store.edge_count(), model.edge_count());

        assert!(store.queue_enqueue("https://new.example/", "new.example", 0, 5.0, "test").unwrap());
        assert!(!store.queue_enqueue("https://new.example/", "new.example", 0, 5.0, "test").unwrap());
        let batch = store.queue_next(5).unwrap();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].source, "test");
        assert_eq!(store.queue_counts().in_progress, 1);
        store.queue_finish(&batch[0].url, true).unwrap();
        assert_eq!(store.queue_status("https://new.example/").as_deref(), Some("crawled"));
        assert_eq!(store.queue_counts().crawled, 1);

        // Recrawl requeue works on already-crawled URLs and meta persists.
        assert!(store.queue_requeue("https://new.example/", "new.example", 2, 1.0, "recrawl").unwrap());
        let claimed = store.queue_claim_source("recrawl", 1).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].source, "recrawl");
        store.queue_finish(&claimed[0].url, true).unwrap();
        store.meta_set("recrawl_cursor", "7");
        assert_eq!(store.meta_get("recrawl_cursor").as_deref(), Some("7"));

        store.log_search("دیوار", 10);
        store.log_search("دیوار", 10);
        store.log_search("پایتون", 5);
        assert_eq!(store.popular_queries(5)[0], "دیوار");
        store.log_search("ماینکرفت چیست", 0);
        store.log_search("ماینکرفت چیست", 0);
        let gaps = store.gap_queries(10);
        assert!(gaps.contains(&"ماینکرفت چیست".to_string()));
        assert!(!gaps.contains(&"دیوار".to_string()));
        let weak = store.weak_queries(10, 3);
        assert!(weak.contains(&"ماینکرفت چیست".to_string()));
        assert!(!weak.contains(&"دیوار".to_string()));
        // A previously weak query that later got good results is no longer weak.
        store.log_search("بهبودیافته", 0);
        store.log_search("بهبودیافته", 9);
        assert!(!store.weak_queries(10, 3).contains(&"بهبودیافته".to_string()));
        // AI cache clear/count covers overview, sort and cooldown rows.
        store.put_ai_cache("ov:12:test", "answer", "[]");
        store.put_ai_cache("sort:v3:test", "assessment", "");
        assert_eq!(store.ai_cache_count(), 2);
        assert_eq!(store.clear_ai_cache(), 2);
        assert_eq!(store.ai_cache_count(), 0);

        // Seen ledger + conditional-GET cache + adaptive recrawl schedule.
        assert!(store.seen_mark("https://example.com/a", "example.com"));
        assert!(!store.seen_mark("https://example.com/a", "example.com"));
        assert_eq!(store.seen_count(), 1);
        let c1 = store.http_cache_put("https://example.com/a", "etag1", "lm1", 123, 200, true);
        assert_eq!(c1.change_count, 1);
        let c2 = store.http_cache_put("https://example.com/a", "etag1", "lm1", 123, 200, false);
        assert_eq!(c2.change_count, 1);
        assert!(c2.next_recrawl_at >= c1.next_recrawl_at);
        assert!(store.http_cache_get("https://example.com/a").is_some());
        let listed = store.queue_list(Some("crawled"), 5);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].url, "https://new.example/");
        assert_eq!(store.queue_retry_failed(), 0);
        assert_eq!(store.queue_clear_status("crawled"), 1);
    }
}

#[cfg(test)]
mod social_tests {
    use super::*;

    #[test]
    fn users_sessions_and_stats_work() {
        let store = Store::open_in_memory().unwrap();
        let u = store
            .create_user("ali_92", "علی", "ali@example.com", "salt", "hash")
            .unwrap();
        assert_eq!(u.username, "ali_92");
        assert!(store
            .create_user("ali_92", "dup", "", "s", "h")
            .is_err());
        let auth = store.find_user_auth("ali_92").unwrap();
        assert_eq!(auth.pass_hash, "hash");
        store.create_session("tok123", u.id, 3600);
        assert_eq!(store.user_by_session("tok123").unwrap().id, u.id);
        assert!(store.user_by_session("wrong").is_none());
        store.delete_session("tok123");
        assert!(store.user_by_session("tok123").is_none());
        store.update_user(u.id, "علی رضایی", "new@example.com").unwrap();
        assert_eq!(store.user_by_id(u.id).unwrap().display_name, "علی رضایی");
        store.log_user_search("u1", "قیمت گوشی");
        store.log_user_search("u1", "قیمت گوشی");
        store.log_user_search("u1", "خبر");
        assert_eq!(store.recent_user_searches("u1", 5), vec!["خبر", "قیمت گوشی"]);
        // Rapid duplicate logs ("قیمت گوشی" twice) collapse into one row.
        assert_eq!(store.user_stats("u1").searches, 2);
        store.delete_user_search("u1", Some("خبر"));
        assert_eq!(store.recent_user_searches("u1", 5), vec!["قیمت گوشی"]);
        store.delete_user_search("u1", None);
        assert!(store.recent_user_searches("u1", 5).is_empty());
        assert_eq!(store.user_stats("u1").searches, 0);
    }

    #[test]
    fn threads_messages_feedback_and_notebooks() {
        let store = Store::open_in_memory().unwrap();
        let tid = store.create_thread("u1", "", "ai").unwrap();
        assert!(store.get_thread(tid, "u2").is_none());
        store.touch_thread(tid, "u1", Some("اولین پرسش"));
        let mid = store.add_message(tid, "user", "سلام", "[]").unwrap();
        store
            .add_message(tid, "assistant", "پاسخ", "[{\"title\":\"x\"}]")
            .unwrap();
        let msgs = store.list_messages(tid);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1].role, "assistant");
        let threads = store.list_threads("u1", 10);
        assert_eq!(threads[0].title, "اولین پرسش");
        assert_eq!(threads[0].message_count, 2);
        assert!(store.set_message_feedback(mid, "u1", 1));
        assert!(!store.set_message_feedback(mid, "u2", -1));
        assert!(store.rename_thread(tid, "u1", "عنوان تازه"));
        assert_eq!(store.get_thread(tid, "u1").unwrap().title, "عنوان تازه");
        assert!(!store.delete_thread(tid, "u2"));
        assert!(store.delete_thread(tid, "u1"));
        assert!(store.list_messages(tid).is_empty());

        let bid = store.create_notebook("u1", "دفترچه من").unwrap();
        assert!(store.create_notebook("u1", "  ").is_err());
        let nid = store.add_note(bid, "u1", "یادداشت اول").unwrap();
        assert!(store.add_note(bid, "u2", "hack").is_err());
        assert_eq!(store.list_notebooks("u1")[0].notes.len(), 1);
        assert!(!store.delete_note(nid, "u2"));
        assert!(store.delete_note(nid, "u1"));
        assert!(store.delete_notebook(bid, "u1"));
        store.put_ai_cache("k", "answer", "[]");
        assert_eq!(store.get_ai_cache("k").unwrap().0, "answer");
    }

    #[test]
    fn suggest_site_tracks_queue_status_and_survives_index_hygiene() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .queue_suggest("https://example.ir/page", "example.ir", 950.0)
            .unwrap();
        store.record_suggestion(
            "u1",
            "ali",
            "https://example.ir/page",
            "example.ir",
            "please crawl",
        );
        let items = store.suggestions_for("u1", 5);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].status, "pending");
        // Startup hygiene must not drop user-suggested rows for indexed domains.
        let mut known = std::collections::HashSet::new();
        known.insert("example.ir".to_string());
        store.queue_drop_indexed(&known);
        let items = store.suggestions_for("u1", 5);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].status, "pending");
        // Claiming user-suggest rows makes the status visible as in_progress.
        let claimed = store.queue_claim_source("user-suggest", 3).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(store.suggestions_for("u1", 5)[0].status, "in_progress");
        store.queue_finish("https://example.ir/page", true).unwrap();
        assert_eq!(store.suggestions_for("u1", 5)[0].status, "crawled");
        assert!(store.suggestions_for("u2", 5).is_empty());
    }

    #[test]
    fn failed_crawl_errors_are_recorded_and_only_transient_ones_retry() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .queue_enqueue("https://a.ir/", "a.ir", 0, 100.0, "seed")
            .unwrap();
        store
            .queue_enqueue("https://b.ir/", "b.ir", 0, 100.0, "seed")
            .unwrap();
        store
            .queue_enqueue("https://c.ir/", "c.ir", 0, 100.0, "seed")
            .unwrap();
        let batch = store.queue_next(3).unwrap();
        let url_of = |batch: &[QueueItem], dom: &str| {
            batch.iter().find(|i| i.domain == dom).unwrap().url.clone()
        };
        store
            .queue_finish_error(&url_of(&batch, "a.ir"), false, "timeout: a")
            .unwrap();
        store
            .queue_finish_error(&url_of(&batch, "b.ir"), false, "robots blocked")
            .unwrap();
        store
            .queue_finish_error(&url_of(&batch, "c.ir"), false, "HTTP 503 for c")
            .unwrap();
        assert_eq!(store.queue_requeue_retryable(1, 10), 0);
        assert_eq!(store.queue_requeue_retryable(2, 10), 2);
        let pending = store.queue_next(10).unwrap();
        let mut doms: Vec<String> = pending.iter().map(|i| i.domain.clone()).collect();
        doms.sort();
        assert_eq!(doms, vec!["a.ir".to_string(), "c.ir".to_string()]);
        // Transient rows were retried once (attempts now 2) and fail again:
        // max_attempts=2 must stop further retries.
        for it in &pending {
            store
                .queue_finish_error(&it.url, false, "timeout again")
                .unwrap();
        }
        assert_eq!(store.queue_requeue_retryable(2, 10), 0);
        assert_eq!(store.queue_counts().failed, 3);
    }

    #[test]
    fn queue_enqueue_many_with_seen_batches_and_records_seen() {
        let mut store = Store::open_in_memory().unwrap();
        let rows = vec![
            (
                "https://a.ir/".to_string(),
                "a.ir".to_string(),
                0,
                100.0,
                "outlink".to_string(),
            ),
            (
                "https://a.ir/page".to_string(),
                "a.ir".to_string(),
                1,
                90.0,
                "page".to_string(),
            ),
        ];
        assert_eq!(store.queue_enqueue_many_with_seen(&rows).unwrap(), 2);
        assert_eq!(store.queue_counts().pending, 2);
        assert_eq!(store.seen_count(), 2);
        // Re-running is idempotent for the queue and does not touch seen rows.
        assert_eq!(store.queue_enqueue_many_with_seen(&rows).unwrap(), 0);
        assert_eq!(store.queue_counts().pending, 2);
        assert_eq!(store.seen_count(), 2);
        let batch = store.queue_next(10).unwrap();
        assert_eq!(batch.len(), 2);
        assert!(batch.iter().any(|i| i.url == "https://a.ir/page" && i.depth == 1));
        assert!(store.queue_enqueue_many_with_seen(&[]).unwrap() == 0);
    }

    #[test]
    fn wave_claim_prefers_distinct_domains_and_fills_remaining_slots() {
        let mut store = Store::open_in_memory().unwrap();
        // Three pages from one high-priority site plus three other sites.
        for (u, d, p) in [
            ("https://big.ir/1", "big.ir", 1000.0),
            ("https://big.ir/2", "big.ir", 990.0),
            ("https://big.ir/3", "big.ir", 980.0),
            ("https://a.ir/", "a.ir", 100.0),
            ("https://b.ir/", "b.ir", 90.0),
            ("https://c.ir/", "c.ir", 80.0),
        ] {
            store.queue_enqueue(u, d, 0, p, "page").unwrap();
        }
        let wave = store.queue_next_wave(4).unwrap();
        assert_eq!(wave.len(), 4);
        let doms: Vec<&str> = wave.iter().map(|i| i.domain.as_str()).collect();
        let distinct: std::collections::HashSet<&str> = doms.iter().copied().collect();
        assert_eq!(distinct.len(), 4, "first four slots must be four distinct sites: {doms:?}");
        // One page per site was claimed; duplicate pages from big.ir wait.
        assert!(!wave.iter().any(|i| i.url == "https://big.ir/2"));
        assert!(wave.iter().any(|i| i.url == "https://big.ir/1"));
        // Next wave claims the remaining big.ir pages (and tops up only if
        // fewer distinct pending domains than lanes exist).
        let next = store.queue_next_wave(10).unwrap();
        assert_eq!(next.len(), 2);
        assert!(next.iter().any(|i| i.url == "https://big.ir/2"));
        assert!(next.iter().any(|i| i.url == "https://big.ir/3"));
    }

    #[test]
    fn generic_enqueue_many_sets_depth_priority_source_and_ignores_dupes() {
        let mut store = Store::open_in_memory().unwrap();
        let rows = vec![
            ("https://ex.ir/a".to_string(), "ex.ir".to_string(), 2, 800.0, "page".to_string()),
            ("https://ex.ir/b".to_string(), "ex.ir".to_string(), 1, 900.0, "page".to_string()),
        ];
        assert_eq!(store.queue_enqueue_many(&rows).unwrap(), 2);
        assert_eq!(store.queue_enqueue_many(&rows).unwrap(), 0);
        let claimed = store.queue_next(2).unwrap();
        assert_eq!(claimed[0].url, "https://ex.ir/b");
        assert_eq!(claimed[0].depth, 1);
        assert_eq!(claimed[0].priority, 900.0);
        assert_eq!(claimed[0].source, "page");
    }

    #[test]
    fn admin_queue_search_filters_sorts_and_paginates() {
        let store = Store::open_in_memory().unwrap();
        store.queue_admin_add("https://a.ir/1", "a.ir", 0, 100.0, "admin", true).unwrap();
        store.queue_admin_add("https://a.ir/2", "a.ir", 1, 300.0, "page", true).unwrap();
        store.queue_admin_add("https://b.ir/1", "b.ir", 0, 200.0, "seed", true).unwrap();
        let (total, all) = store.queue_search(&QueueFilter { limit: 10, ..Default::default() });
        assert_eq!(total, 3);
        assert_eq!(all[0].url, "https://a.ir/2");
        let (total, page) = store.queue_search(&QueueFilter { status: Some("pending".into()), source: Some("page".into()), limit: 10, ..Default::default() });
        assert_eq!(total, 1);
        assert_eq!(page[0].priority, 300.0);
        let (_, dom) = store.queue_search(&QueueFilter { domain: Some("a.ir".into()), sort: Some("url".into()), limit: 10, ..Default::default() });
        assert_eq!(dom.len(), 2);
        assert_eq!(dom[0].url, "https://a.ir/1");
        let (_, text) = store.queue_search(&QueueFilter { q: Some("b.ir".into()), limit: 10, ..Default::default() });
        assert_eq!(text.len(), 1);
        let (total, page) = store.queue_search(&QueueFilter { limit: 1, offset: 1, ..Default::default() });
        assert_eq!(total, 3);
        assert_eq!(page.len(), 1);
        let top = store.queue_top_domains(1);
        // Top pending counts: a.ir has 2 pending.
        assert_eq!(top[0].0, "a.ir");
        assert_eq!(top[0].1, 2);
    }

    #[test]
    fn admin_queue_actions_requeue_boost_delete_and_audit() {
        let mut store = Store::open_in_memory().unwrap();
        assert!(store.queue_admin_add("https://x.ir/", "x.ir", 0, 100.0, "admin", true).unwrap());
        assert!(!store.queue_admin_add("https://x.ir/", "x.ir", 0, 100.0, "admin", false).unwrap());
        assert!(store.queue_boost("https://x.ir/", 50.0));
        assert!(store.queue_set_priority("https://x.ir/", 500.0));
        assert!(store.queue_set_depth("https://x.ir/", 3));
        let row = store.queue_row("https://x.ir/").unwrap();
        assert_eq!(row.priority, 500.0);
        assert_eq!(row.depth, 3);
        // Claim it, then verify requeue refuses in-progress rows.
        let claimed = store.queue_next_wave(1).unwrap();
        assert_eq!(claimed.len(), 1);
        assert!(!store.queue_requeue_url("https://x.ir/"));
        assert_eq!(store.queue_reset_in_progress(), 1);
        assert!(store.queue_requeue_url("https://x.ir/"));
        assert_eq!(store.queue_row("https://x.ir/").unwrap().attempts, 0);
        assert!(store.queue_delete_url("https://x.ir/"));
        assert!(store.queue_row("https://x.ir/").is_none());
        store.audit_log("tester", "queue.delete", "https://x.ir/");
        let audit = store.audit_recent(10);
        assert_eq!(audit.len(), 1);
        assert_eq!(audit[0].actor, "tester");
        assert_eq!(audit[0].action, "queue.delete");
        // Domain operations.
        store.queue_admin_add("https://sub.y.ir/a", "sub.y.ir", 0, 1.0, "admin", true).unwrap();
        store.queue_admin_add("https://y.ir/b", "y.ir", 0, 1.0, "admin", true).unwrap();
        store.queue_admin_add("https://z.ir/", "z.ir", 0, 1.0, "admin", true).unwrap();
        assert_eq!(store.queue_delete_domain("y.ir", None), 2);
        assert!(store.queue_row("https://z.ir/").is_some());
        store.queue_admin_add("https://y.ir/c", "y.ir", 0, 1.0, "admin", true).unwrap();
        assert!(store.queue_delete_url("https://z.ir/"));
        let claimed = store.queue_next_wave(1).unwrap();
        assert_eq!(claimed[0].url, "https://y.ir/c");
        store.queue_finish("https://y.ir/c", false).unwrap();
        assert_eq!(store.queue_requeue_domain("y.ir", Some(777.0)), 1);
        let row = store.queue_row("https://y.ir/c").unwrap();
        assert_eq!(row.priority, 777.0);
        assert_eq!(row.status, "pending");
    }

    #[test]
    fn admin_policy_claim_filters_allow_and_block_in_sql() {
        let mut store = Store::open_in_memory().unwrap();
        for (u, d, p) in [
            ("https://blocked.ir/1", "blocked.ir", 500.0),
            ("https://sub.blocked.ir/1", "sub.blocked.ir", 490.0),
            ("https://allowed.ir/1", "allowed.ir", 100.0),
            ("https://a.allowed.ir/1", "a.allowed.ir", 90.0),
            ("https://other.ir/1", "other.ir", 400.0),
        ] {
            store.queue_enqueue_many(&vec![(u.to_string(), d.to_string(), 0, p, "seed".to_string())]).unwrap();
        }
        // Block domain + its subdomains, top up up to 3/domain.
        let claimed = store.queue_next_wave_policy(10, &[], &["blocked.ir".into()]).unwrap();
        let urls: Vec<_> = claimed.iter().map(|i| i.url.as_str()).collect();
        assert!(!urls.iter().any(|u| u.contains("blocked")));
        assert!(urls.contains(&"https://other.ir/1"));
        assert!(urls.contains(&"https://allowed.ir/1"));
        assert!(urls.contains(&"https://a.allowed.ir/1"));
        let _ = store.queue_reset_in_progress();
        // Allow-list only allowed.ir (+ subdomain).
        let claimed = store.queue_next_wave_policy(10, &["allowed.ir".into()], &["a.allowed.ir".into()]).unwrap();
        let urls: Vec<_> = claimed.iter().map(|i| i.url.as_str()).collect();
        assert_eq!(urls, vec!["https://allowed.ir/1"]);
        // Source-filtered claim also honors policy.
        store.queue_enqueue_many(&vec![
            ("https://u1.ir/".into(), "u1.ir".into(), 0, 10.0, "user-suggest".into()),
            ("https://u2.ir/".into(), "u2.ir".into(), 0, 9.0, "user-suggest".into()),
        ]).unwrap();
        let claimed = store.queue_claim_source_policy("user-suggest", 5, &[], &["u1.ir".into()]).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].url, "https://u2.ir/");
    }

    #[test]
    fn stale_in_progress_rows_are_recovered_to_pending() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .queue_enqueue("https://stale.ir/", "stale.ir", 0, 100.0, "seed")
            .unwrap();
        let claimed = store.queue_next_wave(10).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(store.queue_counts().pending, 0);
        assert_eq!(store.queue_reset_in_progress(), 1);
        assert_eq!(store.queue_counts().pending, 1);
        assert_eq!(store.queue_counts().in_progress, 0);
        assert_eq!(store.queue_next_wave(10).unwrap().len(), 1);
    }
}
