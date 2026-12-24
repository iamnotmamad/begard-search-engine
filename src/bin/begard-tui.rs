//! Begard full crawl-management TUI console (English-only UI for terminal
//! bidi safety).
//!
//! Tabs: 1 Dashboard · 2 Queue · 3 Controls · 4 Domains · 5 Audit/Suggestions
//!       · 6 Search.
//! Operates directly on the SQLite store (`crawl_meta`, `crawl_queue`,
//! `crawl_audit`, …) so changes are picked up live by a running `begard serve`
//! process, and can trigger a server tick over HTTP.
//!
//! Usage: begard-tui [--data DIR] [--server http://127.0.0.1:5000]

use begard::crawl_admin::{
    domain_matches, parse_urls, process_rss_mb, CrawlControl, CrawlControlPatch,
};
use begard::index::{Doc, Index};
use begard::server::{load_docs, save_docs};
use begard::store::{AuditEntry, DomainStat, QueueCounts, QueueFilter, QueueRow, Store, SuggestedUrl};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::ExecutableCommand;
use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};
use serde_json::Value;
use std::io::stdout;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

const STATUS_FILTERS: [&str; 5] = ["all", "pending", "in_progress", "failed", "crawled"];
const SOURCE_FILTERS: [&str; 7] = ["all", "user-suggest", "recrawl", "page", "outlink", "seed", "admin"];

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Dashboard,
    Queue,
    Controls,
    Domains,
    Audit,
    Search,
}

impl Tab {
    fn next(self) -> Self {
        match self {
            Tab::Dashboard => Tab::Queue,
            Tab::Queue => Tab::Controls,
            Tab::Controls => Tab::Domains,
            Tab::Domains => Tab::Audit,
            Tab::Audit => Tab::Search,
            Tab::Search => Tab::Dashboard,
        }
    }
    fn prev(self) -> Self {
        match self {
            Tab::Dashboard => Tab::Search,
            Tab::Queue => Tab::Dashboard,
            Tab::Controls => Tab::Queue,
            Tab::Domains => Tab::Controls,
            Tab::Audit => Tab::Domains,
            Tab::Search => Tab::Audit,
        }
    }
    fn title(self) -> &'static str {
        match self {
            Tab::Dashboard => "1 Dashboard",
            Tab::Queue => "2 Queue",
            Tab::Controls => "3 Controls",
            Tab::Domains => "4 Domains",
            Tab::Audit => "5 Audit / Suggestions",
            Tab::Search => "6 Search",
        }
    }
}

enum InputKind {
    QueueAdd,
    QueueFilter,
    Search,
    CtrlNumber(usize),
    CtrlList(usize),
}

enum Confirm {
    DeleteUrl(String),
    DeleteDomain(String),
    ClearFailed,
    ClearCrawled,
    PurgeDomainQueue(String),
    PurgeDomainIndex(String),
}

impl Confirm {
    fn prompt(&self) -> String {
        match self {
            Confirm::DeleteUrl(u) => format!("delete frontier row {u}? (y/n)"),
            Confirm::DeleteDomain(d) => format!("delete ALL frontier rows for {d}? (y/n)"),
            Confirm::ClearFailed => "delete ALL failed frontier rows? (y/n)".into(),
            Confirm::ClearCrawled => "delete ALL crawled frontier rows? (y/n)".into(),
            Confirm::PurgeDomainQueue(d) => format!("delete frontier queue rows for {d}? (y/n)"),
            Confirm::PurgeDomainIndex(d) => {
                format!("purge {d} from frontier AND index (docs.json/SQLite)? (y/n)")
            }
        }
    }
}

enum Msg {
    Tick(String),
    Server(Option<Value>),
}

struct App {
    store: Store,
    data_dir: PathBuf,
    server: String,
    tab: Tab,
    // corpus (search + purge)
    docs: Vec<Doc>,
    index: Index,
    // live snapshots
    control: CrawlControl,
    ctrl_draft: CrawlControl,
    ctrl_dirty: bool,
    ctrl_selected: usize,
    counts: QueueCounts,
    status_sources: Vec<(String, String, usize)>,
    top_domains: Vec<(String, usize, usize, usize, usize)>,
    failures: Vec<QueueRow>,
    audit: Vec<AuditEntry>,
    domains: Vec<DomainStat>,
    suggestions: Vec<SuggestedUrl>,
    http_cache: (usize, usize),
    seen: usize,
    rss_mb: u64,
    server_status: Option<Value>,
    // queue tab
    queue_items: Vec<QueueRow>,
    queue_total: usize,
    queue_status_idx: usize,
    queue_source_idx: usize,
    queue_text: String,
    queue_selected: usize,
    // domains tab
    domain_selected: usize,
    // audit tab
    audit_scroll: usize,
    // input / confirm
    input: Option<(InputKind, String)>,
    confirm: Option<Confirm>,
    // search tab
    results: Vec<String>,
    // activity
    logs: Vec<String>,
    ticking: bool,
    last_refresh: Instant,
}

impl App {
    fn new(store: Store, data_dir: PathBuf, server: String) -> Self {
        let docs = load_docs(&data_dir);
        let index = Index::from_docs(docs.clone());
        let control = CrawlControl::load(&store);
        let mut app = App {
            store,
            data_dir,
            server,
            tab: Tab::Dashboard,
            docs,
            index,
            control: control.clone(),
            ctrl_draft: control,
            ctrl_dirty: false,
            ctrl_selected: 0,
            counts: QueueCounts::default(),
            status_sources: Vec::new(),
            top_domains: Vec::new(),
            failures: Vec::new(),
            audit: Vec::new(),
            domains: Vec::new(),
            suggestions: Vec::new(),
            http_cache: (0, 0),
            seen: 0,
            rss_mb: process_rss_mb(),
            server_status: None,
            queue_items: Vec::new(),
            queue_total: 0,
            queue_status_idx: 0,
            queue_source_idx: 0,
            queue_text: String::new(),
            queue_selected: 0,
            domain_selected: 0,
            audit_scroll: 0,
            input: None,
            confirm: None,
            results: Vec::new(),
            logs: vec!["Begard crawl console ready. 1-6 tabs · Tab switches · ? footer shows keys · q quits".into()],
            ticking: false,
            last_refresh: Instant::now(),
        };
        app.refresh();
        app
    }

    fn log(&mut self, line: impl Into<String>) {
        self.logs.push(line.into());
        if self.logs.len() > 150 {
            self.logs.remove(0);
        }
    }

    fn refresh(&mut self) {
        if !self.ctrl_dirty {
            self.control = CrawlControl::load(&self.store);
            self.ctrl_draft = self.control.clone();
        }
        self.counts = self.store.queue_counts();
        self.status_sources = self.store.queue_status_sources();
        self.top_domains = self.store.queue_top_domains(10);
        self.failures = self
            .store
            .queue_search(&QueueFilter {
                status: Some("failed".into()),
                sort: Some("updated".into()),
                limit: 8,
                ..Default::default()
            })
            .1;
        self.audit = self.store.audit_recent(120);
        let mut ds: Vec<DomainStat> = self.store.domain_stats_all().into_values().collect();
        ds.sort_by(|a, b| {
            b.fetches
                .cmp(&a.fetches)
                .then_with(|| b.new_pages.cmp(&a.new_pages))
                .then_with(|| a.domain.cmp(&b.domain))
        });
        self.domains = ds;
        self.suggestions = self.store.suggestions_recent(20);
        self.http_cache = self.store.http_cache_stats();
        self.seen = self.store.seen_count();
        self.rss_mb = process_rss_mb();
        self.refresh_queue();
        if self.domain_selected >= self.domains.len() {
            self.domain_selected = self.domains.len().saturating_sub(1);
        }
        self.last_refresh = Instant::now();
    }

    fn refresh_queue(&mut self) {
        let filter = QueueFilter {
            status: Some(STATUS_FILTERS[self.queue_status_idx].to_string()),
            source: Some(SOURCE_FILTERS[self.queue_source_idx].to_string()),
            q: if self.queue_text.is_empty() {
                None
            } else {
                Some(self.queue_text.clone())
            },
            sort: Some("priority".into()),
            limit: 300,
            offset: 0,
            domain: None,
        };
        let (total, items) = self.store.queue_search(&filter);
        self.queue_total = total;
        self.queue_items = items;
        if self.queue_selected >= self.queue_items.len() {
            self.queue_selected = self.queue_items.len().saturating_sub(1);
        }
    }

    fn selected_queue(&self) -> Option<&QueueRow> {
        self.queue_items.get(self.queue_selected)
    }

    fn selected_domain(&self) -> Option<&DomainStat> {
        self.domains.get(self.domain_selected)
    }

    fn patch_control(&mut self, patch: CrawlControlPatch) {
        let next = CrawlControl::load(&self.store).apply(&patch).save(&self.store);
        self.store.audit_log(
            "tui",
            "control",
            &serde_json::to_string(&next).unwrap_or_default(),
        );
        self.control = next.clone();
        if !self.ctrl_dirty {
            self.ctrl_draft = next;
        }
        self.log(format!(
            "control saved: paused={} auto={} interval={}s batch={}",
            self.control.paused, self.control.auto_enabled, self.control.interval_secs, self.control.batch
        ));
    }

    fn save_controls(&mut self) {
        let next = self.ctrl_draft.clone().save(&self.store);
        let patch = CrawlControlPatch {
            paused: Some(next.paused),
            auto_enabled: Some(next.auto_enabled),
            interval_secs: Some(next.interval_secs),
            batch: Some(next.batch),
            window_override: Some(next.window_override),
            max_pending: Some(next.max_pending),
            max_discovery_rows: Some(next.max_discovery_rows),
            recrawl_enabled: Some(next.recrawl_enabled),
            follow_discovery: Some(next.follow_discovery),
            discovery_enabled: Some(next.discovery_enabled),
            allow_domains: Some(next.allow_domains.clone()),
            block_domains: Some(next.block_domains.clone()),
            safe_search_forced: Some(next.safe_search_forced),
            search_agent: Some(next.search_agent),
            ai_sort: Some(next.ai_sort),
            web_fetch: Some(next.web_fetch),
            rescue: Some(next.rescue),
            sorter_agent: Some(next.sorter_agent),
            finder_helper_agent: Some(next.finder_helper_agent),
            result_agent: Some(next.result_agent),
        };
        // Re-apply through `apply` so audit log records the exact patch shape.
        let saved = CrawlControl::load(&self.store).apply(&patch).save(&self.store);
        self.store.audit_log(
            "tui",
            "control",
            &serde_json::to_string(&saved).unwrap_or_default(),
        );
        self.control = saved.clone();
        self.ctrl_draft = saved;
        self.ctrl_dirty = false;
        self.log("controls saved to crawl_meta (live server picks it up within 1s)");
    }

    fn adjust_control(&mut self, idx: usize, delta: i64) {
        let d = &mut self.ctrl_draft;
        match idx {
            0 => d.paused = !d.paused,
            1 => d.auto_enabled = !d.auto_enabled,
            2 => d.interval_secs = (d.interval_secs as i64 + delta * 5).clamp(5, 86_400) as u64,
            3 => d.batch = (d.batch as i64 + delta * 10).clamp(0, 1024) as usize,
            4 => d.window_override = (d.window_override as i64 + delta * 10).clamp(0, 4096) as usize,
            5 => d.max_pending = (d.max_pending as i64 + delta * 1000).clamp(0, 1_000_000) as usize,
            6 => d.max_discovery_rows = (d.max_discovery_rows as i64 + delta * 500).clamp(0, 20_000) as usize,
            7 => d.recrawl_enabled = !d.recrawl_enabled,
            8 => d.follow_discovery = !d.follow_discovery,
            9 => d.discovery_enabled = !d.discovery_enabled,
            12 => d.safe_search_forced = !d.safe_search_forced,
            13 => d.search_agent = cycle_flag(d.search_agent),
            14 => d.ai_sort = cycle_flag(d.ai_sort),
            15 => d.web_fetch = cycle_flag(d.web_fetch),
            16 => d.rescue = cycle_flag(d.rescue),
            17 => d.sorter_agent = cycle_flag(d.sorter_agent),
            18 => d.finder_helper_agent = cycle_flag(d.finder_helper_agent),
            19 => d.result_agent = cycle_flag(d.result_agent),
            _ => return,
        }
        self.ctrl_dirty = true;
    }

    fn purge_domain(&mut self, domain: &str, index: bool) {
        let queue_removed = self.store.queue_delete_domain(domain, None);
        let mut docs_removed = 0usize;
        if index {
            let before = self.docs.len();
            self.docs.retain(|d| !domain_matches(&d.domain, domain));
            docs_removed = before - self.docs.len();
            if docs_removed > 0 {
                for (i, d) in self.docs.iter_mut().enumerate() {
                    d.id = i;
                }
                if let Err(e) = save_docs(&self.data_dir, &self.docs) {
                    self.log(format!("purge save failed: {e}"));
                }
                if let Err(e) = self.store.sync_docs(&self.docs) {
                    self.log(format!("purge sqlite sync failed: {e}"));
                }
                self.index = Index::from_docs(self.docs.clone());
            }
        }
        self.store.audit_log(
            "tui",
            "purge_domain",
            &format!("{domain} queue_removed={queue_removed} docs_removed={docs_removed}"),
        );
        self.log(format!(
            "purged {domain}: queue_removed={queue_removed} docs_removed={docs_removed}"
        ));
        self.refresh();
    }

    fn apply_input(&mut self, kind: InputKind, text: String) {
        match kind {
            InputKind::QueueAdd => {
                let (parsed, skipped) = parse_urls(&text);
                let mut added = 0usize;
                let mut existing = 0usize;
                for p in &parsed {
                    match self
                        .store
                        .queue_admin_add(&p.url, &p.domain, 0, 2000.0, "admin", true)
                    {
                        Ok(true) => added += 1,
                        Ok(false) => existing += 1,
                        Err(e) => self.log(format!("add failed {}: {e}", p.url)),
                    }
                }
                self.store
                    .audit_log("tui", "queue.add", &format!("added={added} existing={existing} skipped={}", skipped.len()));
                self.log(format!(
                    "add URLs: added={added} existing={existing} skipped={}",
                    skipped.len()
                ));
                for s in skipped {
                    self.log(format!("  skipped: {s}"));
                }
            }
            InputKind::QueueFilter => {
                self.queue_text = text.trim().to_string();
                self.queue_selected = 0;
            }
            InputKind::Search => {
                let q = text.trim().to_string();
                let hits = self.index.search(&q, 15);
                self.results = hits
                    .iter()
                    .map(|(i, score)| {
                        let d = &self.index.docs()[*i];
                        format!("{score:.2}  {} — {}", d.title, d.url)
                    })
                    .collect();
                if self.results.is_empty() {
                    self.results.push(format!("no results for «{q}»"));
                }
                self.log(format!("search: {q}"));
            }
            InputKind::CtrlNumber(idx) => {
                let trimmed = text.trim();
                let parsed = trimmed.parse::<i64>().ok();
                if let Some(v) = parsed {
                    let v = v.max(0);
                    let d = &mut self.ctrl_draft;
                    match idx {
                        2 => d.interval_secs = v.clamp(5, 86_400) as u64,
                        3 => d.batch = v.min(1024) as usize,
                        4 => d.window_override = v.min(4096) as usize,
                        5 => d.max_pending = v.min(1_000_000) as usize,
                        6 => d.max_discovery_rows = v.min(20_000) as usize,
                        _ => {}
                    }
                    self.ctrl_dirty = true;
                } else {
                    self.log(format!("not a number: {trimmed}"));
                }
            }
            InputKind::CtrlList(idx) => {
                let list: Vec<String> = text
                    .split(|c| c == ',' || c == '\n')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if idx == 10 {
                    self.ctrl_draft.allow_domains = list;
                } else if idx == 11 {
                    self.ctrl_draft.block_domains = list;
                }
                self.ctrl_dirty = true;
            }
        }
    }
}

fn cycle_flag(v: Option<bool>) -> Option<bool> {
    match v {
        None => Some(true),
        Some(true) => Some(false),
        Some(false) => None,
    }
}

fn tri_label(v: Option<bool>) -> &'static str {
    match v {
        None => "default (server flag)",
        Some(true) => "forced ON",
        Some(false) => "forced OFF",
    }
}

fn control_fields(d: &CrawlControl) -> Vec<(String, String)> {
    vec![
        ("paused".into(), format!("{}  (pause all crawling; force tick can override)", d.paused)),
        ("auto_enabled".into(), format!("{}  (background auto-crawl loop)", d.auto_enabled)),
        ("interval_secs".into(), format!("{}s  (min 5)", d.interval_secs)),
        ("batch".into(), format!("{}  (0 = full worker pool)", d.batch)),
        ("window_override".into(), format!("{}  (0 = adaptive AIMD window)", d.window_override)),
        ("max_pending".into(), format!("{}  (0 = no frontier soft cap override)", d.max_pending)),
        ("max_discovery_rows".into(), format!("{}  (0 disables page-by-page recursion)", d.max_discovery_rows)),
        ("recrawl_enabled".into(), format!("{}  (refresh known pages rotation)", d.recrawl_enabled)),
        ("follow_discovery".into(), format!("{}  (immediate internal/external link discovery)", d.follow_discovery)),
        ("discovery_enabled".into(), format!("{}  (keyless ddgs web-search discovery; no API key)", d.discovery_enabled)),
        ("allow_domains".into(), format!("[{}]", d.allow_domains.join(", "))),
        ("block_domains".into(), format!("[{}]", d.block_domains.join(", "))),
        ("safe_search_forced".into(), format!("{}  (admin lock: force Safe Search ON for all users)", d.safe_search_forced)),
        ("search_agent".into(), format!("{}  (AI Overview / AI Mode chat)", tri_label(d.search_agent))),
        ("ai_sort".into(), format!("{}  (AI result sorting + Safe Search aware)", tri_label(d.ai_sort))),
        ("web_fetch".into(), format!("{}  (live page fetch for AI answers)", tri_label(d.web_fetch))),
        ("rescue".into(), format!("{}  (keyless external search rescue)", tri_label(d.rescue))),
        ("sorter_agent".into(), format!("{}  (lexicon/site sorter agent)", tri_label(d.sorter_agent))),
        ("finder_helper_agent".into(), format!("{}  (model finder helper)", tri_label(d.finder_helper_agent))),
        ("result_agent".into(), format!("{}  (result-quality background agent)", tri_label(d.result_agent))),
    ]
}

fn start_tick(tx: Sender<Msg>, force: bool, server: String) {
    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
            let _ = tx.send(Msg::Tick("tick: runtime error".into()));
            return;
        };
        let msg = rt.block_on(async move {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(190))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());
            let body = serde_json::json!({"force": force});
            let token = std::env::var("BEGARD_ADMIN_PASSWORD")
                .or_else(|_| std::env::var("BEGARD_ADMIN_TOKEN"))
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| begard::crawl_admin::DEFAULT_ADMIN_PASSWORD.to_string());
            match client
                .post(format!(
                    "{}/api/v1/admin/crawl/tick",
                    server.trim_end_matches('/')
                ))
                .header("X-Admin-Token", token)
                .json(&body)
                .send()
                .await
            {
                Ok(r) => {
                    let status = r.status();
                    let text = r.text().await.unwrap_or_default();
                    let msg = serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|v| {
                            v.get("report")
                                .and_then(|rep| rep.get("message"))
                                .and_then(|m| m.as_str())
                                .map(|s| s.to_string())
                        })
                        .unwrap_or_else(|| text.chars().take(300).collect());
                    format!("tick {status}: {msg}")
                }
                Err(e) => format!("tick request failed ({server}): {e}"),
            }
        });
        let _ = tx.send(Msg::Tick(msg));
    });
}

fn spawn_server_ping(tx: Sender<Msg>, server: String) {
    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
            return;
        };
        rt.block_on(async move {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_millis(900))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());
            loop {
                let status = match client
                    .get(format!("{}/api/v1/crawler", server.trim_end_matches('/')))
                    .send()
                    .await
                {
                    Ok(r) if r.status().is_success() => r.json::<Value>().await.ok(),
                    _ => None,
                };
                if tx.send(Msg::Server(status)).is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });
    });
}

fn draw(frame: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(1),
            Constraint::Min(10),
            Constraint::Length(4),
        ])
        .split(frame.area());

    let server_line = match &app.server_status {
        Some(v) => format!(
            "online window={} cycles={} docs={} pending={}",
            v.get("adaptive_window").and_then(|x| x.as_u64()).unwrap_or(0),
            v.get("cycles").and_then(|x| x.as_u64()).unwrap_or(0),
            app.docs.len(),
            v.get("queue_pending").and_then(|x| x.as_u64()).unwrap_or(0),
        ),
        None => format!("offline ({})", app.server),
    };
    let header = format!(
        "Begard Crawl Console | {} | queue P{} IP{} F{} C{} | paused={} auto={} | server: {} | RSS {}MB",
        app.data_dir.display(),
        app.counts.pending,
        app.counts.in_progress,
        app.counts.failed,
        app.counts.crawled,
        app.control.paused,
        app.control.auto_enabled,
        server_line,
        app.rss_mb
    );
    frame.render_widget(
        Paragraph::new(header).block(Block::default().borders(Borders::ALL).title("Crawl management")),
        chunks[0],
    );

    let tabs = [
        Tab::Dashboard,
        Tab::Queue,
        Tab::Controls,
        Tab::Domains,
        Tab::Audit,
        Tab::Search,
    ]
    .iter()
    .map(|t| {
        if *t == app.tab {
            Span::styled(format!(" {} ", t.title()), Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD))
        } else {
            Span::raw(format!(" {} ", t.title()))
        }
    })
    .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(Line::from(tabs)), chunks[1]);

    match app.tab {
        Tab::Dashboard => draw_dashboard(frame, app, chunks[2]),
        Tab::Queue => draw_queue(frame, app, chunks[2]),
        Tab::Controls => draw_controls(frame, app, chunks[2]),
        Tab::Domains => draw_domains(frame, app, chunks[2]),
        Tab::Audit => draw_audit(frame, app, chunks[2]),
        Tab::Search => draw_search(frame, app, chunks[2]),
    }

    let footer_lines: Vec<Line> = if let Some(c) = &app.confirm {
        vec![
            Line::from(Span::styled(c.prompt(), Style::default().fg(Color::Yellow))),
            Line::from("press y to confirm, any other key cancels"),
        ]
    } else if let Some((kind, buf)) = &app.input {
        let prompt = match kind {
            InputKind::QueueAdd => "Add URLs (space/comma/newline separated; bare domains get https://)",
            InputKind::QueueFilter => "Queue text filter (url/domain/source/error; empty clears)",
            InputKind::Search => "Search corpus",
            InputKind::CtrlNumber(_) => "Enter number (empty cancels)",
            InputKind::CtrlList(idx) if *idx == 10 => "Allow domains (comma separated, empty = all)",
            InputKind::CtrlList(_) => "Block domains (comma separated, empty = none)",
        };
        vec![
            Line::from(format!("{prompt}:")),
            Line::from(Span::styled(format!("> {buf}▌"), Style::default().fg(Color::Cyan))),
            Line::from("Enter save · Esc cancel"),
        ]
    } else {
        let help = match app.tab {
            Tab::Dashboard => "t tick · T force tick · p pause · a auto · f follow · c recrawl · R refresh · ? tabs/keys",
            Tab::Queue => "a add · r requeue · b boost · d delete · D del domain · F retry failed · X clear failed · I reset in-progress · c clear crawled · i drop indexed · f status · o source · / filter · x clear filters",
            Tab::Controls => "↑↓ select · ←→ toggle/-/+ · Enter edit · s save · r revert",
            Tab::Domains => "↑↓ select · x purge queue · p purge queue+index",
            Tab::Audit => "↑↓ scroll audit · R refresh",
            Tab::Search => "Enter or / search · Esc clear results · ↑↓ scroll",
        };
        vec![
            Line::from(help),
            Line::from("1-6 tabs · Tab/Shift-Tab cycle · q quit"),
            Line::from(app.logs.last().cloned().unwrap_or_default()),
        ]
    };
    frame.render_widget(
        Paragraph::new(footer_lines)
            .wrap(Wrap { trim: false })
            .block(Block::default().borders(Borders::ALL).title("Keys / input")),
        chunks[3],
    );
}

fn draw_dashboard(frame: &mut Frame, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
        .split(area);
    let fields = control_fields(&app.control);
    let mut left: Vec<Line> = vec![
        Line::from(format!(
            "frontier  pending={}  in_progress={}  failed={}  crawled={}  seen={}",
            app.counts.pending, app.counts.in_progress, app.counts.failed, app.counts.crawled, app.seen
        )),
        Line::from(format!(
            "index     docs={}  docs.json={}  http_cache={} rows / {} due  rss={}MB",
            app.index.len(),
            app.docs.len(),
            app.http_cache.0,
            app.http_cache.1,
            app.rss_mb
        )),
        Line::from("control:"),
    ];
    for (k, v) in fields.iter().take(11) {
        left.push(Line::from(format!("  {k:<19} {v}")));
    }
    if let Some(v) = &app.server_status {
        left.push(Line::from(format!(
            "server    enabled={} cycles={} window={} workers={} last_added={} last_failed={} last_error={}",
            v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false),
            v.get("cycles").and_then(|x| x.as_u64()).unwrap_or(0),
            v.get("adaptive_window").and_then(|x| x.as_u64()).unwrap_or(0),
            v.get("workers").and_then(|x| x.as_u64()).unwrap_or(0),
            v.get("last_added").and_then(|x| x.as_u64()).unwrap_or(0),
            v.get("last_failed").and_then(|x| x.as_u64()).unwrap_or(0),
            v.get("last_error").and_then(|x| x.as_str()).unwrap_or("-"),
        )));
    }
    left.push(Line::from(""));
    left.push(Line::from(Span::styled("by status / source", Style::default().add_modifier(Modifier::BOLD))));
    for (st, src, n) in app.status_sources.iter().take(12) {
        left.push(Line::from(format!("  {st:<12} {src:<14} {n}")));
    }
    left.push(Line::from(""));
    left.push(Line::from(Span::styled("top pending domains", Style::default().add_modifier(Modifier::BOLD))));
    for (d, p, ip, f, c) in app.top_domains.iter() {
        left.push(Line::from(format!(
            "  {d:<32} P{p} IP{ip} F{f} C{c}"
        )));
    }
    frame.render_widget(
        Paragraph::new(left)
            .wrap(Wrap { trim: false })
            .block(Block::default().borders(Borders::ALL).title("Status")),
        cols[0],
    );
    let mut right: Vec<Line> = vec![Line::from(Span::styled(
        "recent failed frontier rows",
        Style::default().add_modifier(Modifier::BOLD),
    ))];
    if app.failures.is_empty() {
        right.push(Line::from("  (none)"));
    }
    for r in &app.failures {
        right.push(Line::from(format!(
            "  [x{}] {} — {}",
            r.attempts,
            r.domain,
            r.last_error.chars().take(70).collect::<String>()
        )));
    }
    right.push(Line::from(""));
    right.push(Line::from(Span::styled("recent audit", Style::default().add_modifier(Modifier::BOLD))));
    for a in app.audit.iter().take(18) {
        right.push(Line::from(format!(
            "  {} {}: {}",
            a.actor,
            a.action,
            a.detail.chars().take(72).collect::<String>()
        )));
    }
    right.push(Line::from(""));
    right.push(Line::from(Span::styled("session log", Style::default().add_modifier(Modifier::BOLD))));
    for l in app.logs.iter().rev().take(8).rev() {
        right.push(Line::from(format!("  {l}")));
    }
    frame.render_widget(
        Paragraph::new(right)
            .wrap(Wrap { trim: false })
            .block(Block::default().borders(Borders::ALL).title("Activity")),
        cols[1],
    );
}

fn draw_queue(frame: &mut Frame, app: &App, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(4), Constraint::Length(4)])
        .split(area);
    let filter_line = format!(
        "filter: status={} source={} text=\"{}\"  |  showing {} of {} rows",
        STATUS_FILTERS[app.queue_status_idx],
        SOURCE_FILTERS[app.queue_source_idx],
        app.queue_text,
        app.queue_items.len(),
        app.queue_total
    );
    frame.render_widget(
        Paragraph::new(filter_line).block(Block::default().borders(Borders::ALL).title("Queue filter")),
        chunks[0],
    );
    let items: Vec<ListItem> = app
        .queue_items
        .iter()
        .map(|r| {
            let status_style = match r.status.as_str() {
                "pending" => Style::default().fg(Color::Cyan),
                "in_progress" => Style::default().fg(Color::Yellow),
                "failed" => Style::default().fg(Color::Red),
                "crawled" => Style::default().fg(Color::Green),
                _ => Style::default(),
            };
            let err = if r.last_error.is_empty() {
                String::new()
            } else {
                format!("  ! {}", r.last_error.chars().take(36).collect::<String>())
            };
            ListItem::new(Line::from(vec![
                Span::raw(format!("{:>7.0} ", r.priority)),
                Span::styled(format!("{:<11} ", r.status), status_style),
                Span::raw(format!("{:<10} ", r.source)),
                Span::raw(format!("x{:<2} ", r.attempts)),
                Span::raw(format!("{}  ", r.domain)),
                Span::raw(r.url.chars().take(70).collect::<String>()),
                Span::styled(err, Style::default().fg(Color::DarkGray)),
            ]))
        })
        .collect();
    let mut state = ListState::default();
    if !app.queue_items.is_empty() {
        state.select(Some(app.queue_selected));
    }
    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title("Frontier rows (↑↓ select)"))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
        .highlight_symbol("▶ ");
    frame.render_stateful_widget(list, chunks[1], &mut state);

    let detail = match app.selected_queue() {
        Some(r) => format!(
            "{} | depth={} status={} attempts={} updated={} | {}",
            r.url,
            r.depth,
            r.status,
            r.attempts,
            r.updated_at,
            if r.last_error.is_empty() { "no error" } else { &r.last_error }
        ),
        None => "no matching rows".to_string(),
    };
    frame.render_widget(
        Paragraph::new(detail)
            .wrap(Wrap { trim: true })
            .block(Block::default().borders(Borders::ALL).title("Selected")),
        chunks[2],
    );
}

fn draw_controls(frame: &mut Frame, app: &App, area: Rect) {
    let fields = control_fields(&app.ctrl_draft);
    let items: Vec<ListItem> = fields
        .iter()
        .enumerate()
        .map(|(i, (k, v))| {
            ListItem::new(Line::from(format!("{:>2}. {k:<19} {v}", i)))
        })
        .collect();
    let mut state = ListState::default();
    state.select(Some(app.ctrl_selected));
    let title = if app.ctrl_dirty {
        "Crawl controls — UNSAVED changes (press s to save, r to revert)"
    } else {
        "Crawl controls (live, persisted in crawl_meta)"
    };
    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(title))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD))
        .highlight_symbol("▶ ");
    frame.render_stateful_widget(list, area, &mut state);
}

fn draw_domains(frame: &mut Frame, app: &App, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(4), Constraint::Length(4)])
        .split(area);
    let items: Vec<ListItem> = app
        .domains
        .iter()
        .take(500)
        .map(|d| {
            ListItem::new(Line::from(format!(
                "{:<38} fetches={:<4} new={:<3} stale={:<2} productivity={:.2}",
                d.domain, d.fetches, d.new_pages, d.stale_streak, d.productivity
            )))
        })
        .collect();
    let mut state = ListState::default();
    if !app.domains.is_empty() {
        state.select(Some(app.domain_selected));
    }
    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title("Domain productivity (crawl_domain_stats)"))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
        .highlight_symbol("▶ ");
    frame.render_stateful_widget(list, chunks[0], &mut state);
    let detail = match app.selected_domain() {
        Some(d) => format!(
            "{} · fetches={} new_pages={} stale_streak={} productivity={:.3} · x: delete queue rows · p: purge queue+index",
            d.domain, d.fetches, d.new_pages, d.stale_streak, d.productivity
        ),
        None => "no domain stats yet".into(),
    };
    frame.render_widget(
        Paragraph::new(detail)
            .wrap(Wrap { trim: true })
            .block(Block::default().borders(Borders::ALL).title("Selected domain")),
        chunks[1],
    );
}

fn draw_audit(frame: &mut Frame, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
        .split(area);
    let audit_lines: Vec<Line> = app
        .audit
        .iter()
        .skip(app.audit_scroll)
        .map(|a| {
            Line::from(format!(
                "{} {} {}: {}",
                a.id,
                a.actor,
                a.action,
                a.detail.chars().take(110).collect::<String>()
            ))
        })
        .collect();
    frame.render_widget(
        Paragraph::new(audit_lines)
            .wrap(Wrap { trim: false })
            .block(Block::default().borders(Borders::ALL).title("Audit log (newest first)")),
        cols[0],
    );
    let sug_lines: Vec<Line> = if app.suggestions.is_empty() {
        vec![Line::from("(no user suggestions yet)")]
    } else {
        app.suggestions
            .iter()
            .map(|s| {
                Line::from(format!(
                    "{:<11} x{} {} — {}",
                    s.status, s.attempts, s.domain, s.url
                ))
            })
            .collect()
    };
    frame.render_widget(
        Paragraph::new(sug_lines)
            .wrap(Wrap { trim: false })
            .block(Block::default().borders(Borders::ALL).title("User suggestions")),
        cols[1],
    );
}

fn draw_search(frame: &mut Frame, app: &App, area: Rect) {
    let lines: Vec<Line> = if app.results.is_empty() {
        vec![
            Line::from(format!("Corpus: {} docs, {} domains", app.index.len(), app.index.domain_counts().len())),
            Line::from("Press Enter or / to search the loaded corpus."),
        ]
    } else {
        app.results.iter().map(|r| Line::from(r.clone())).collect()
    };
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(Block::default().borders(Borders::ALL).title("Corpus search")),
        area,
    );
}

fn run(
    terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>,
    app: &mut App,
    rx: &Receiver<Msg>,
    tx: &Sender<Msg>,
) -> Result<(), Box<dyn std::error::Error>> {
    loop {
        terminal.draw(|f| draw(f, app))?;

        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Tick(line) => {
                    app.ticking = false;
                    app.log(line);
                }
                Msg::Server(status) => {
                    app.server_status = status;
                }
            }
        }
        if app.last_refresh.elapsed() >= Duration::from_millis(900) {
            app.refresh();
        }

        if !event::poll(Duration::from_millis(90))? {
            continue;
        }
        let Event::Key(key) = event::read()? else { continue };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            break;
        }

        // Confirmation prompt.
        if let Some(confirm) = app.confirm.take() {
            if matches!(key.code, KeyCode::Char('y') | KeyCode::Char('Y')) {
                match confirm {
                    Confirm::DeleteUrl(url) => {
                        let ok = app.store.queue_delete_url(&url);
                        app.store.audit_log("tui", "queue.delete", &url);
                        app.log(format!("delete url: {} {url}", if ok { "ok" } else { "missing" }));
                    }
                    Confirm::DeleteDomain(domain) => {
                        let n = app.store.queue_delete_domain(&domain, None);
                        app.store
                            .audit_log("tui", "queue.delete_domain", &format!("{domain} removed={n}"));
                        app.log(format!("deleted {n} queue rows for {domain}"));
                    }
                    Confirm::ClearFailed => {
                        let n = app.store.queue_clear_status("failed");
                        app.store.audit_log("tui", "queue.clear_failed", &format!("removed={n}"));
                        app.log(format!("cleared {n} failed rows"));
                    }
                    Confirm::ClearCrawled => {
                        let n = app.store.queue_clear_status("crawled");
                        app.store.audit_log("tui", "queue.clear_crawled", &format!("removed={n}"));
                        app.log(format!("cleared {n} crawled rows"));
                    }
                    Confirm::PurgeDomainQueue(domain) => {
                        let n = app.store.queue_delete_domain(&domain, None);
                        app.store
                            .audit_log("tui", "queue.delete_domain", &format!("{domain} removed={n}"));
                        app.log(format!("deleted {n} queue rows for {domain}"));
                    }
                    Confirm::PurgeDomainIndex(domain) => {
                        app.purge_domain(&domain, true);
                    }
                }
                app.refresh();
            } else {
                app.log("cancelled");
            }
            continue;
        }

        // Text/input prompt.
        if let Some((kind, mut buf)) = app.input.take() {
            match key.code {
                KeyCode::Esc => {
                    app.log("input cancelled");
                }
                KeyCode::Enter => {
                    app.apply_input(kind, buf.clone());
                    app.refresh();
                }
                KeyCode::Backspace => {
                    buf.pop();
                    app.input = Some((kind, buf));
                }
                KeyCode::Char(c) => {
                    buf.push(c);
                    app.input = Some((kind, buf));
                }
                _ => {
                    app.input = Some((kind, buf));
                }
            }
            continue;
        }

        // Global tab/quit navigation.
        match key.code {
            KeyCode::Tab => {
                app.tab = app.tab.next();
                continue;
            }
            KeyCode::BackTab => {
                app.tab = app.tab.prev();
                continue;
            }
            KeyCode::Char('1') => {
                app.tab = Tab::Dashboard;
                continue;
            }
            KeyCode::Char('2') => {
                app.tab = Tab::Queue;
                continue;
            }
            KeyCode::Char('3') => {
                app.tab = Tab::Controls;
                continue;
            }
            KeyCode::Char('4') => {
                app.tab = Tab::Domains;
                continue;
            }
            KeyCode::Char('5') => {
                app.tab = Tab::Audit;
                continue;
            }
            KeyCode::Char('6') => {
                app.tab = Tab::Search;
                continue;
            }
            KeyCode::Char('q') => break,
            _ => {}
        }

        match app.tab {
            Tab::Dashboard => match key.code {
                KeyCode::Char('t') => {
                    if !app.ticking {
                        app.ticking = true;
                        app.log("triggering server tick…");
                        start_tick(tx.clone(), false, app.server.clone());
                    } else {
                        app.log("tick already running in this TUI");
                    }
                }
                KeyCode::Char('T') => {
                    if !app.ticking {
                        app.ticking = true;
                        app.log("triggering FORCED server tick…");
                        start_tick(tx.clone(), true, app.server.clone());
                    }
                }
                KeyCode::Char('p') => {
                    let paused = !app.control.paused;
                    app.patch_control(CrawlControlPatch {
                        paused: Some(paused),
                        ..Default::default()
                    });
                    app.refresh();
                }
                KeyCode::Char('a') => {
                    let on = !app.control.auto_enabled;
                    app.patch_control(CrawlControlPatch {
                        auto_enabled: Some(on),
                        ..Default::default()
                    });
                    app.refresh();
                }
                KeyCode::Char('f') => {
                    let on = !app.control.follow_discovery;
                    app.patch_control(CrawlControlPatch {
                        follow_discovery: Some(on),
                        ..Default::default()
                    });
                    app.refresh();
                }
                KeyCode::Char('c') => {
                    let on = !app.control.recrawl_enabled;
                    app.patch_control(CrawlControlPatch {
                        recrawl_enabled: Some(on),
                        ..Default::default()
                    });
                    app.refresh();
                }
                KeyCode::Char('R') => app.refresh(),
                _ => {}
            },
            Tab::Queue => {
                let len = app.queue_items.len();
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        app.queue_selected = app.queue_selected.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if app.queue_selected + 1 < len {
                            app.queue_selected += 1;
                        }
                    }
                    KeyCode::PageUp => app.queue_selected = app.queue_selected.saturating_sub(20),
                    KeyCode::PageDown => {
                        app.queue_selected = (app.queue_selected + 20).min(len.saturating_sub(1));
                    }
                    KeyCode::Home | KeyCode::Char('g') => app.queue_selected = 0,
                    KeyCode::End | KeyCode::Char('G') => {
                        app.queue_selected = len.saturating_sub(1);
                    }
                    KeyCode::Char('f') => {
                        app.queue_status_idx = (app.queue_status_idx + 1) % STATUS_FILTERS.len();
                        app.queue_selected = 0;
                        app.refresh_queue();
                    }
                    KeyCode::Char('o') => {
                        app.queue_source_idx = (app.queue_source_idx + 1) % SOURCE_FILTERS.len();
                        app.queue_selected = 0;
                        app.refresh_queue();
                    }
                    KeyCode::Char('/') => {
                        app.input = Some((InputKind::QueueFilter, app.queue_text.clone()));
                    }
                    KeyCode::Char('x') => {
                        app.queue_text.clear();
                        app.queue_status_idx = 0;
                        app.queue_source_idx = 0;
                        app.queue_selected = 0;
                        app.refresh_queue();
                    }
                    KeyCode::Char('a') => {
                        app.input = Some((InputKind::QueueAdd, String::new()));
                    }
                    KeyCode::Char('r') => {
                        if let Some(row) = app.selected_queue().cloned() {
                            let ok = app.store.queue_requeue_url(&row.url);
                            app.store.audit_log("tui", "queue.requeue", &row.url);
                            app.log(format!(
                                "requeue {}: {}",
                                row.url,
                                if ok { "ok" } else { "skipped (in progress?)" }
                            ));
                            app.refresh();
                        }
                    }
                    KeyCode::Char('b') => {
                        let delta = if key.modifiers.contains(KeyModifiers::SHIFT) { 5000.0 } else { 1000.0 };
                        if let Some(row) = app.selected_queue().cloned() {
                            let ok = app.store.queue_boost(&row.url, delta);
                            app.store
                                .audit_log("tui", "queue.boost", &format!("{} +{delta}", row.url));
                            app.log(format!("boost {}: +{delta} {}", row.url, if ok { "ok" } else { "missing" }));
                            app.refresh();
                        }
                    }
                    KeyCode::Char('d') => {
                        if let Some(row) = app.selected_queue().cloned() {
                            app.confirm = Some(Confirm::DeleteUrl(row.url));
                        }
                    }
                    KeyCode::Char('D') => {
                        if let Some(row) = app.selected_queue().cloned() {
                            app.confirm = Some(Confirm::DeleteDomain(row.domain));
                        }
                    }
                    KeyCode::Char('F') => {
                        let n = app.store.queue_retry_failed();
                        app.store.audit_log("tui", "queue.retry_failed", &format!("requeued={n}"));
                        app.log(format!("retry failed: requeued {n}"));
                        app.refresh();
                    }
                    KeyCode::Char('X') => app.confirm = Some(Confirm::ClearFailed),
                    KeyCode::Char('c') => app.confirm = Some(Confirm::ClearCrawled),
                    KeyCode::Char('I') => {
                        let n = app.store.queue_reset_in_progress();
                        app.store.audit_log("tui", "queue.reset_in_progress", &format!("reset={n}"));
                        app.log(format!("reset in-progress: {n}"));
                        app.refresh();
                    }
                    KeyCode::Char('i') => {
                        let known: std::collections::HashSet<String> = app
                            .index
                            .docs()
                            .iter()
                            .map(|d| d.domain.trim_start_matches("www.").to_lowercase())
                            .collect();
                        let n = app.store.queue_drop_indexed(&known);
                        app.store.audit_log("tui", "queue.drop_indexed", &format!("removed={n}"));
                        app.log(format!("dropped {n} pending rows for indexed domains"));
                        app.refresh();
                    }
                    _ => {}
                }
            }
            Tab::Controls => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    app.ctrl_selected = app.ctrl_selected.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    app.ctrl_selected = (app.ctrl_selected + 1).min(19);
                }
                KeyCode::Left | KeyCode::Char('-') => app.adjust_control(app.ctrl_selected, -1),
                KeyCode::Right | KeyCode::Char('+') => app.adjust_control(app.ctrl_selected, 1),
                KeyCode::Char(' ') => app.adjust_control(app.ctrl_selected, 1),
                KeyCode::Enter => match app.ctrl_selected {
                    0 | 1 | 7 | 8 | 9 | 12..=19 => app.adjust_control(app.ctrl_selected, 1),
                    2..=6 => {
                        app.input = Some((InputKind::CtrlNumber(app.ctrl_selected), String::new()));
                    }
                    10 | 11 => {
                        let cur = if app.ctrl_selected == 10 {
                            app.ctrl_draft.allow_domains.join(", ")
                        } else {
                            app.ctrl_draft.block_domains.join(", ")
                        };
                        app.input = Some((InputKind::CtrlList(app.ctrl_selected), cur));
                    }
                    _ => {}
                },
                KeyCode::Char('s') => app.save_controls(),
                KeyCode::Char('r') => {
                    app.ctrl_draft = CrawlControl::load(&app.store);
                    app.ctrl_dirty = false;
                    app.log("controls reverted from crawl_meta");
                }
                _ => {}
            },
            Tab::Domains => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    app.domain_selected = app.domain_selected.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if app.domain_selected + 1 < app.domains.len() {
                        app.domain_selected += 1;
                    }
                }
                KeyCode::Char('x') => {
                    if let Some(d) = app.selected_domain().cloned() {
                        app.confirm = Some(Confirm::PurgeDomainQueue(d.domain));
                    }
                }
                KeyCode::Char('p') => {
                    if let Some(d) = app.selected_domain().cloned() {
                        app.confirm = Some(Confirm::PurgeDomainIndex(d.domain));
                    }
                }
                _ => {}
            },
            Tab::Audit => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    app.audit_scroll = app.audit_scroll.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if app.audit_scroll + 1 < app.audit.len() {
                        app.audit_scroll += 1;
                    }
                }
                KeyCode::PageUp => app.audit_scroll = app.audit_scroll.saturating_sub(15),
                KeyCode::PageDown => {
                    app.audit_scroll = (app.audit_scroll + 15).min(app.audit.len().saturating_sub(1));
                }
                KeyCode::Char('R') => app.refresh(),
                _ => {}
            },
            Tab::Search => match key.code {
                KeyCode::Enter | KeyCode::Char('/') => {
                    app.input = Some((InputKind::Search, String::new()));
                }
                KeyCode::Esc => app.results.clear(),
                _ => {}
            },
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let data_dir = args
        .windows(2)
        .find(|w| w[0] == "--data")
        .map(|w| PathBuf::from(&w[1]))
        .unwrap_or_else(|| PathBuf::from("data"));
    let server = args
        .windows(2)
        .find(|w| w[0] == "--server")
        .map(|w| w[1].clone())
        .unwrap_or_else(|| "http://127.0.0.1:5000".to_string());

    let store = Store::open(&data_dir)?;
    let mut app = App::new(store, data_dir, server.clone());
    let (tx, rx): (Sender<Msg>, Receiver<Msg>) = channel();
    spawn_server_ping(tx.clone(), server);

    enable_raw_mode()?;
    stdout().execute(EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;
    let result = run(&mut terminal, &mut app, &rx, &tx);

    disable_raw_mode()?;
    stdout().execute(LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    result
}
