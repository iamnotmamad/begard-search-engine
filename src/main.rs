use begard::crawl_admin::{parse_urls, CrawlControl, CrawlControlPatch};
use begard::crawler;
use begard::index::{demo_docs, Doc, Index};
use begard::server::{load_docs, save_docs, AppState};
use begard::store::{QueueFilter, Store};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinSet;

fn arg<'a>(args: &'a [String], flag: &str) -> Option<&'a String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| &w[1])
}

fn data_dir(args: &[String]) -> PathBuf {
    arg(args, "--data")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("data"))
}

fn norm_host(url: &str) -> String {
    url.split("://")
        .nth(1)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or("")
        .trim_start_matches("www.")
        .to_lowercase()
}

/// Concurrent homepage-first seed crawl: many independent sites in parallel
/// (bounded by `workers`) with a short per-request timeout. One worker per
/// seed URL, so a slow/dead host never blocks the rest of the batch.
async fn bulk_crawl_seeds(
    dir: &PathBuf,
    seeds: &[String],
    workers: usize,
    base: crawler::CrawlConfig,
    timeout_secs: u64,
    max_sites: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut docs = load_docs(dir);
    let mut known_domains: HashSet<String> = docs
        .iter()
        .map(|d| d.domain.trim_start_matches("www.").to_lowercase())
        .collect();
    let mut known_urls: HashSet<String> = docs.iter().map(|d| d.url.clone()).collect();
    let mut seen_seed_hosts: HashSet<String> = HashSet::new();
    let mut jobs: Vec<String> = Vec::new();
    for url in seeds {
        if max_sites > 0 && jobs.len() >= max_sites {
            break;
        }
        let host = norm_host(url);
        if host.is_empty()
            || known_domains.contains(&host)
            || !seen_seed_hosts.insert(host) // dedupe seeds by host
        {
            continue;
        }
        jobs.push(url.clone());
    }
    let total = jobs.len();
    println!(
        "Bulk crawl: {total} new-site seeds (from {} candidates; workers={workers}, {} pages/site, depth {}, timeout {}s)…",
        seeds.len(),
        base.max_pages,
        base.max_depth,
        timeout_secs
    );
    let client = begard::fetch::secure_client_builder()
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(begard::fetch::safe_redirect_policy(10))
        .user_agent("BegardBot/2.0")
        .build()?;
    let mut set: JoinSet<(String, Result<Vec<Doc>, String>)> = JoinSet::new();
    let mut it = jobs.into_iter();
    let mut done = 0usize;
    let mut ok_sites = 0usize;
    let mut new_pages = 0usize;
    let mut failed = 0usize;
    let mut shown_fail = 0usize;
    loop {
        while set.len() < workers {
            let Some(url) = it.next() else { break };
            let c = client.clone();
            let cfg = crawler::CrawlConfig {
                max_pages: base.max_pages,
                max_depth: base.max_depth,
                same_host_only: true,
                delay_ms: base.delay_ms,
                mode: base.mode,
                max_new_sites: 0,
                known_domains: HashSet::new(),
                known_urls: HashSet::new(),
                // Sitemap/feed seeding is pointless for a 1-page homepage budget.
                use_sitemap: base.use_sitemap && base.max_pages > 1,
                use_feeds: base.use_feeds && base.max_pages > 1,
                max_sitemaps: base.max_sitemaps,
                respect_nofollow: base.respect_nofollow,
                max_links_per_page: base.max_links_per_page,
                deep: base.deep,
                max_pages_per_section: base.max_pages_per_section,
            };
            set.spawn(async move {
                let res = crawler::crawl_site(&c, &url, 0, &cfg, |_| {}).await;
                (url, res)
            });
        }
        let Some(joined) = set.join_next().await else { break };
        done += 1;
        match joined {
            Ok((_url, Ok(got))) if !got.is_empty() => {
                let first_dom = got[0]
                    .domain
                    .trim_start_matches("www.")
                    .to_lowercase();
                let mut added = 0usize;
                let mut next_id = docs.iter().map(|d| d.id + 1).max().unwrap_or(0);
                if !known_domains.contains(&first_dom) && !first_dom.is_empty() {
                    known_domains.insert(first_dom.clone());
                    for mut d in got {
                        let dom = d.domain.trim_start_matches("www.").to_lowercase();
                        if dom != first_dom || !known_urls.insert(d.url.clone()) {
                            continue;
                        }
                        d.id = next_id;
                        next_id += 1;
                        docs.push(d);
                        added += 1;
                        new_pages += 1;
                    }
                }
                if added > 0 {
                    ok_sites += 1;
                } else {
                    failed += 1;
                }
            }
            Ok((url, Ok(_))) => {
                failed += 1;
                if shown_fail < 12 {
                    shown_fail += 1;
                    println!("  empty: {url}");
                }
            }
            Ok((url, Err(e))) => {
                failed += 1;
                if shown_fail < 12 {
                    shown_fail += 1;
                    println!("  skip: {url} — {e}");
                }
            }
            Err(e) => {
                failed += 1;
                println!("  worker error: {e}");
            }
        }
        // Persist periodically so the live server hot-reloads progress.
        if done % 20 == 0 || set.is_empty() {
            save_docs(dir, &docs)?;
            println!(
                "[{done}/{total}] new sites={ok_sites} docs={} failed={failed}",
                docs.len()
            );
        }
    }
    save_docs(dir, &docs)?;
    println!(
        "Bulk done: {done}/{total} attempted, {ok_sites} new sites, {new_pages} pages, {failed} failed/skipped; total {} docs.",
        docs.len()
    );
    Ok(())
}


fn parse_csv_list(v: &str) -> Vec<String> {
    v.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn print_control(c: &CrawlControl) {
    println!("control:");
    println!("  paused={} auto_enabled={} interval={}s batch={} window_override={}", c.paused, c.auto_enabled, c.interval_secs, if c.batch == 0 { 0 } else { c.batch }, c.window_override);
    println!("  max_pending={} max_discovery_rows={} recrawl={} follow_discovery={} discovery_enabled={}", c.max_pending, c.max_discovery_rows, c.recrawl_enabled, c.follow_discovery, c.discovery_enabled);
    println!("  safe_search_forced={}", c.safe_search_forced);
    let tri = |v: Option<bool>| match v { None => "default", Some(true) => "on", Some(false) => "off" };
    println!(
        "  flags: search_agent={} ai_sort={} web_fetch={} rescue={} sorter_agent={} finder_helper_agent={} result_agent={}",
        tri(c.search_agent), tri(c.ai_sort), tri(c.web_fetch), tri(c.rescue),
        tri(c.sorter_agent), tri(c.finder_helper_agent), tri(c.result_agent)
    );
    println!("  allow_domains=[{}]", c.allow_domains.join(", "));
    println!("  block_domains=[{}]", c.block_domains.join(", "));
}

async fn crawl_admin_cmd(args: &[String], dir: &PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("help");
    let flag = |name: &str| arg(args, name).cloned();
    let has = |name: &str| args.iter().any(|a| a == name);
    // POSIX-ish positional extraction: flags may appear anywhere after the
    // subcommand (e.g. `crawl-admin boost --data DIR URL --delta 500`), so
    // skip known flags + their values before picking positionals. pos[0] is
    // the subcommand itself.
    const VALUE_FLAGS: &[&str] = &[
        "--data", "--server", "--token", "--priority", "--delta", "--depth",
        "--status", "--source", "--q", "--search", "--sort", "--limit", "--offset",
        "--format", "--file", "--interval", "--batch", "--window", "--max-pending",
        "--max-discovery", "--auto", "--paused", "--recrawl", "--follow", "--discovery", "--allow", "--block",
        "--safe-search-forced", "--safe-search", "--search-agent", "--ai-sort", "--web-fetch", "--rescue",
        "--sorter-agent", "--finder-helper-agent", "--result-agent",
    ];
    let mut pos: Vec<&String> = Vec::new();
    {
        let mut i = 2usize;
        while i < args.len() {
            let a = &args[i];
            if VALUE_FLAGS.contains(&a.as_str()) {
                i += 2;
                continue;
            }
            if a.starts_with("--") {
                i += 1;
                continue;
            }
            pos.push(a);
            i += 1;
        }
    }
    let json_out = has("--json");
    match sub {
        "status" => {
            let store = Store::open(dir)?;
            let control = CrawlControl::load(&store);
            let counts = store.queue_counts();
            let sources = store.queue_status_sources();
            let top = store.queue_top_domains(10);
            let (cache_rows, cache_due) = store.http_cache_stats();
            let audit = store.audit_recent(5);
            let known: HashSet<String> = load_docs(dir)
                .iter()
                .map(|d| d.domain.trim_start_matches("www.").to_lowercase())
                .collect();
            let docs = load_docs(dir).len();
            if json_out {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                    "control": control,
                    "counts": {
                        "pending": counts.pending, "in_progress": counts.in_progress,
                        "crawled": counts.crawled, "failed": counts.failed
                    },
                    "queue_status_source": sources.iter().map(|(s, src, n)| serde_json::json!({"status": s, "source": src, "count": n})).collect::<Vec<_>>(),
                    "top_domains": top.iter().map(|(d, p, ip, f, c)| serde_json::json!({"domain": d, "pending": p, "in_progress": ip, "failed": f, "crawled": c})).collect::<Vec<_>>(),
                    "http_cache": {"rows": cache_rows, "due": cache_due},
                    "seen_urls": store.seen_count(),
                    "docs_json": docs, "indexed_domains": known.len(),
                    "audit": audit,
                    "rss_mb": begard::crawl_admin::process_rss_mb(),
                }))?);
                return Ok(());
            }
            println!("docs.json: {docs} ({} domains) | seen URLs: {} | http_cache: {cache_rows} rows, {cache_due} due", known.len(), store.seen_count());
            println!("frontier: pending={} in_progress={} crawled={} failed={}", counts.pending, counts.in_progress, counts.crawled, counts.failed);
            print_control(&control);
            println!("by status/source:");
            for (st, src, n) in &sources {
                println!("  {st:<12} {src:<14} {n}");
            }
            println!("top pending domains:");
            for (d, p, ip, f, c) in &top {
                println!("  {d:<34} pending={p} in_progress={ip} failed={f} crawled={c}");
            }
            println!("recent audit:");
            for a in &audit {
                println!("  [{}] {} {} — {}", a.ts, a.actor, a.action, a.detail);
            }
        }
        "queue" => {
            let store = Store::open(dir)?;
            let filter = QueueFilter {
                status: flag("--status"),
                domain: flag("--domain"),
                source: flag("--source"),
                q: flag("--q").or_else(|| flag("--search")),
                sort: flag("--sort"),
                limit: flag("--limit").and_then(|v| v.parse().ok()).unwrap_or(50),
                offset: flag("--offset").and_then(|v| v.parse().ok()).unwrap_or(0),
            };
            let (total, items) = store.queue_search(&filter);
            if json_out {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                    "total": total, "limit": filter.limit, "offset": filter.offset, "items": items
                }))?);
                return Ok(());
            }
            println!("{total} frontier rows (showing {}):", items.len());
            for r in &items {
                println!(
                    "{:.0}\t{}\t{}\t{} depth={}\tx{}\t{}{}",
                    r.priority,
                    r.status,
                    r.source,
                    r.domain,
                    r.depth,
                    r.attempts,
                    r.url,
                    if r.last_error.is_empty() { String::new() } else { format!("\t<- {}", r.last_error.chars().take(120).collect::<String>()) }
                );
            }
        }
        "add" => {
            let mut raw = String::new();
            for a in pos.iter().skip(1) {
                raw.push_str(a);
                raw.push('\n');
            }
            if let Some(file) = flag("--file") {
                let content = std::fs::read_to_string(&file)?;
                raw.push_str(&content);
            }
            let (parsed, skipped) = parse_urls(&raw);
            if parsed.is_empty() {
                println!("no valid URLs found; skipped: {}", skipped.join("; "));
                return Ok(());
            }
            let priority = flag("--priority").and_then(|v| v.parse::<f64>().ok()).unwrap_or(2000.0);
            let depth = flag("--depth").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
            let source = flag("--source").unwrap_or_else(|| "admin".into());
            let requeue = !has("--no-requeue");
            let store = Store::open(dir)?;
            let (mut added, mut existing) = (0usize, 0usize);
            for p in &parsed {
                match store.queue_admin_add(&p.url, &p.domain, depth, priority, &source, requeue) {
                    Ok(true) => added += 1,
                    Ok(false) => existing += 1,
                    Err(e) => println!("failed {}: {e}", p.url),
                }
            }
            store.audit_log("cli", "queue.add", &format!("added={added} existing={existing} skipped={} priority={priority}", skipped.len()));
            println!("queued: added={added} existing={existing} skipped={} priority={priority} depth={depth} source={source}", skipped.len());
            for s in skipped {
                println!("  skipped: {s}");
            }
        }
        "requeue" | "retry" => {
            let url = pos.get(1).ok_or("usage: begard crawl-admin requeue <url>")?;
            let store = Store::open(dir)?;
            let ok = store.queue_requeue_url(url);
            store.audit_log("cli", "queue.requeue", url);
            println!("{} {url}", if ok { "requeued" } else { "not found / in progress:" });
        }
        "delete" => {
            let url = pos.get(1).ok_or("usage: begard crawl-admin delete <url>")?;
            let store = Store::open(dir)?;
            let ok = store.queue_delete_url(url);
            store.audit_log("cli", "queue.delete", url);
            println!("{} {url}", if ok { "deleted" } else { "not found:" });
        }
        "boost" => {
            let url = pos.get(1).ok_or("usage: begard crawl-admin boost <url> [--priority P | --delta D]")?;
            let store = Store::open(dir)?;
            let ok = if let Some(p) = flag("--priority").and_then(|v| v.parse::<f64>().ok()) {
                store.queue_set_priority(url, p)
            } else {
                let delta = flag("--delta").and_then(|v| v.parse::<f64>().ok()).unwrap_or(1000.0);
                store.queue_boost(url, delta)
            };
            store.audit_log("cli", "queue.boost", url);
            println!("{} {url}", if ok { "updated" } else { "not found:" });
        }
        "set-depth" => {
            let url = pos.get(1).ok_or("usage: begard crawl-admin set-depth <url> <depth>")?;
            let depth: i64 = pos.get(2).ok_or("depth required")?.parse()?;
            let store = Store::open(dir)?;
            let ok = store.queue_set_depth(url, depth);
            println!("{} {url} depth={depth}", if ok { "updated" } else { "not found:" });
        }
        "delete-domain" => {
            let domain = pos.get(1).ok_or("usage: begard crawl-admin delete-domain <domain> [--status S]")?;
            let store = Store::open(dir)?;
            let status = flag("--status");
            let n = store.queue_delete_domain(domain, status.as_deref());
            store.audit_log("cli", "queue.delete_domain", &format!("{domain} removed={n}"));
            println!("removed {n} frontier rows for {domain}");
        }
        "requeue-domain" => {
            let domain = pos.get(1).ok_or("usage: begard crawl-admin requeue-domain <domain> [--priority P]")?;
            let store = Store::open(dir)?;
            let priority = flag("--priority").and_then(|v| v.parse::<f64>().ok());
            let n = store.queue_requeue_domain(domain, priority);
            store.audit_log("cli", "queue.requeue_domain", &format!("{domain} requeued={n}"));
            println!("requeued {n} rows for {domain}");
        }
        "purge-domain" => {
            let domain = pos.get(1).ok_or("usage: begard crawl-admin purge-domain <domain> [--queue-only|--index-only]")?;
            let store = Store::open(dir)?;
            let mut queue_removed = 0usize;
            let mut docs_removed = 0usize;
            if !has("--index-only") {
                queue_removed = store.queue_delete_domain(domain, None);
            }
            if !has("--queue-only") {
                let mut docs = load_docs(dir);
                let before = docs.len();
                let norm = begard::crawl_admin::normalize_domain_pattern(domain);
                docs.retain(|d| !begard::crawl_admin::domain_matches(&d.domain, &norm));
                for (i, d) in docs.iter_mut().enumerate() {
                    d.id = i;
                }
                docs_removed = before - docs.len();
                if docs_removed > 0 {
                    save_docs(dir, &docs)?;
                    let mut store_mut = Store::open(dir)?;
                    store_mut.sync_docs(&docs)?;
                }
            }
            store.audit_log("cli", "purge_domain", &format!("{domain} queue={queue_removed} docs={docs_removed}"));
            println!("purged {domain}: queue_removed={queue_removed} docs_removed={docs_removed}");
        }
        "retry-failed" => {
            let store = Store::open(dir)?;
            let n = store.queue_retry_failed();
            store.audit_log("cli", "queue.retry_failed", &format!("requeued={n}"));
            println!("requeued {n} failed URLs");
        }
        "clear-failed" => {
            let store = Store::open(dir)?;
            let n = store.queue_clear_status("failed");
            store.audit_log("cli", "queue.clear_failed", &format!("removed={n}"));
            println!("removed {n} failed URLs");
        }
        "clear-crawled" => {
            let store = Store::open(dir)?;
            let n = store.queue_clear_status("crawled");
            store.audit_log("cli", "queue.clear_crawled", &format!("removed={n}"));
            println!("removed {n} crawled URLs");
        }
        "reset-in-progress" => {
            let store = Store::open(dir)?;
            let n = store.queue_reset_in_progress();
            store.audit_log("cli", "queue.reset_in_progress", &format!("reset={n}"));
            println!("reset {n} in-progress rows to pending");
        }
        "drop-indexed" => {
            let store = Store::open(dir)?;
            let known: HashSet<String> = load_docs(dir)
                .iter()
                .map(|d| d.domain.trim_start_matches("www.").to_lowercase())
                .collect();
            let n = store.queue_drop_indexed(&known);
            store.audit_log("cli", "queue.drop_indexed", &format!("removed={n}"));
            println!("removed {n} pending rows for already-indexed domains");
        }
        "pause" | "resume" => {
            let store = Store::open(dir)?;
            let patch = CrawlControlPatch { paused: Some(sub == "pause"), ..Default::default() };
            let next = CrawlControl::load(&store).apply(&patch).save(&store);
            store.audit_log("cli", &format!("control.{sub}"), &format!("paused={}", next.paused));
            print_control(&next);
        }
        "control" => {
            let store = Store::open(dir)?;
            let cur = CrawlControl::load(&store);
            let mut patch = CrawlControlPatch::default();
            if let Some(v) = flag("--interval").and_then(|v| v.parse::<u64>().ok()) {
                patch.interval_secs = Some(v);
            }
            if let Some(v) = flag("--batch").and_then(|v| v.parse::<usize>().ok()) {
                patch.batch = Some(v);
            }
            if let Some(v) = flag("--window").and_then(|v| v.parse::<usize>().ok()) {
                patch.window_override = Some(v);
            }
            if let Some(v) = flag("--max-pending").and_then(|v| v.parse::<usize>().ok()) {
                patch.max_pending = Some(v);
            }
            if let Some(v) = flag("--max-discovery").and_then(|v| v.parse::<usize>().ok()) {
                patch.max_discovery_rows = Some(v);
            }
            if let Some(v) = flag("--auto").and_then(|v| begard::crawl_admin::parse_bool(&v)) {
                patch.auto_enabled = Some(v);
            }
            if let Some(v) = flag("--paused").and_then(|v| begard::crawl_admin::parse_bool(&v)) {
                patch.paused = Some(v);
            }
            if let Some(v) = flag("--recrawl").and_then(|v| begard::crawl_admin::parse_bool(&v)) {
                patch.recrawl_enabled = Some(v);
            }
            if let Some(v) = flag("--follow").and_then(|v| begard::crawl_admin::parse_bool(&v)) {
                patch.follow_discovery = Some(v);
            }
            if let Some(v) = flag("--discovery").and_then(|v| begard::crawl_admin::parse_bool(&v)) {
                patch.discovery_enabled = Some(v);
            }
            if let Some(v) = flag("--safe-search-forced").or_else(|| flag("--safe-search")).and_then(|v| begard::crawl_admin::parse_bool(&v)) {
                patch.safe_search_forced = Some(v);
            }
            let tri = |v: &str| -> Option<Option<bool>> {
                let t = v.trim().to_ascii_lowercase();
                if matches!(t.as_str(), "default" | "server" | "reset" | "none" | "null") {
                    Some(None)
                } else {
                    begard::crawl_admin::parse_bool(&t).map(Some)
                }
            };
            if let Some(v) = flag("--search-agent").and_then(|v| tri(&v)) {
                patch.search_agent = Some(v);
            }
            if let Some(v) = flag("--ai-sort").and_then(|v| tri(&v)) {
                patch.ai_sort = Some(v);
            }
            if let Some(v) = flag("--web-fetch").and_then(|v| tri(&v)) {
                patch.web_fetch = Some(v);
            }
            if let Some(v) = flag("--rescue").and_then(|v| tri(&v)) {
                patch.rescue = Some(v);
            }
            if let Some(v) = flag("--sorter-agent").and_then(|v| tri(&v)) {
                patch.sorter_agent = Some(v);
            }
            if let Some(v) = flag("--finder-helper-agent").and_then(|v| tri(&v)) {
                patch.finder_helper_agent = Some(v);
            }
            if let Some(v) = flag("--result-agent").and_then(|v| tri(&v)) {
                patch.result_agent = Some(v);
            }
            if let Some(v) = flag("--allow") {
                patch.allow_domains = Some(parse_csv_list(&v));
            }
            if let Some(v) = flag("--block") {
                patch.block_domains = Some(parse_csv_list(&v));
            }
            let next = cur.apply(&patch).save(&store);
            store.audit_log("cli", "control", &serde_json::to_string(&next).unwrap_or_default());
            if json_out {
                println!("{}", serde_json::to_string_pretty(&next)?);
            } else {
                print_control(&next);
            }
        }
        "discovery" | "web-discovery" => {
            let server = flag("--server").unwrap_or_else(|| "http://127.0.0.1:5000".into());
            let token = flag("--token")
                .or_else(|| std::env::var("BEGARD_ADMIN_PASSWORD").ok())
                .or_else(|| std::env::var("BEGARD_ADMIN_TOKEN").ok())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| begard::crawl_admin::DEFAULT_ADMIN_PASSWORD.to_string());
            let run = has("--run");
            let url = if run {
                format!("{}/api/v1/admin/crawl/discovery/run", server.trim_end_matches('/'))
            } else {
                format!("{}/api/v1/admin/crawl/status", server.trim_end_matches('/'))
            };
            let client = reqwest::Client::new();
            let req = if run {
                client.post(url).json(&serde_json::json!({}))
            } else {
                client.get(url)
            }
            .header("X-Admin-Token", token);
            let resp = req.send().await?;
            let status = resp.status();
            let text = resp.text().await?;
            if json_out {
                println!("{text}");
            } else if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if run {
                    let r = v.get("report").cloned().unwrap_or_default();
                    println!(
                        "{status}: discovery run query={:?} results={} queued={} skipped={:?} error={:?}",
                        r.get("query").and_then(|x| x.as_str()).unwrap_or(""),
                        r.get("results").and_then(|x| x.as_u64()).unwrap_or(0),
                        r.get("queued").and_then(|x| x.as_u64()).unwrap_or(0),
                        r.get("skipped").and_then(|x| x.as_str()),
                        r.get("error").and_then(|x| x.as_str()),
                    );
                } else if let Some(g) = v.get("discovery") {
                    println!("{}", serde_json::to_string_pretty(g)?);
                } else {
                    println!("{status}: {text}");
                }
            } else {
                println!("{status}: {text}");
            }
        }
        "clear-cache" | "clear-ai-cache" => {
            let store = Store::open(dir)?;
            let removed = store.clear_ai_cache();
            let left = store.ai_cache_count();
            let _ = store.audit_log("cli", "cache.clear", &format!("removed={removed}"));
            if json_out {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({"ok": true, "removed": removed, "ai_cache_rows": left}))?);
            } else {
                println!("cleared {removed} AI overview/sort/rescue cache rows ({left} left)");
            }
        }
        "result-agent" | "result-sort" => {
            let server = flag("--server").unwrap_or_else(|| "http://127.0.0.1:5000".into());
            let token = flag("--token")
                .or_else(|| std::env::var("BEGARD_ADMIN_PASSWORD").ok())
                .or_else(|| std::env::var("BEGARD_ADMIN_TOKEN").ok())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| begard::crawl_admin::DEFAULT_ADMIN_PASSWORD.to_string());
            let run = has("--run");
            let url = if run {
                format!("{}/api/v1/admin/agents/result-sort/run", server.trim_end_matches('/'))
            } else {
                format!("{}/api/v1/agents", server.trim_end_matches('/'))
            };
            let client = reqwest::Client::new();
            let req = if run {
                client.post(url).json(&serde_json::json!({}))
            } else {
                client.get(url)
            }
            .header("X-Admin-Token", token);
            let resp = req.send().await?;
            let status = resp.status();
            let text = resp.text().await?;
            if json_out {
                println!("{text}");
            } else if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if run {
                    let r = v.get("report").cloned().unwrap_or_default();
                    println!(
                        "{status}: result-sort {}",
                        r.get("message").and_then(|x| x.as_str()).unwrap_or("")
                    );
                    println!(
                        "queries_checked={} improved={:?} external={} attempted={} indexed={} queued={} skipped={}",
                        r.get("queries_checked").and_then(|x| x.as_u64()).unwrap_or(0),
                        r.get("improved_queries").cloned().unwrap_or_default(),
                        r.get("external_results").and_then(|x| x.as_u64()).unwrap_or(0),
                        r.get("attempted").and_then(|x| x.as_u64()).unwrap_or(0),
                        r.get("indexed").and_then(|x| x.as_u64()).unwrap_or(0),
                        r.get("queued").and_then(|x| x.as_u64()).unwrap_or(0),
                        r.get("skipped").and_then(|x| x.as_u64()).unwrap_or(0),
                    );
                } else if let Some(list) = v.get("agents") {
                    for a in list.as_array().into_iter().flatten() {
                        println!(
                            "{:14} enabled={} llm_optional={} interval={}s runs={} last={} fallback={}",
                            a.get("id").and_then(|x| x.as_str()).unwrap_or(""),
                            a.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false),
                            a.get("llm_optional").and_then(|x| x.as_bool()).unwrap_or(false),
                            a.get("interval_secs").and_then(|x| x.as_u64()).unwrap_or(0),
                            a.pointer("/status/runs").and_then(|x| x.as_u64()).unwrap_or(0),
                            a.pointer("/status/last_summary").and_then(|x| x.as_str()).unwrap_or(""),
                            a.get("deterministic_fallback").and_then(|x| x.as_str()).unwrap_or(""),
                        );
                    }
                } else {
                    println!("{status}: {text}");
                }
            } else {
                println!("{status}: {text}");
            }
        }
        "audit" => {
            let store = Store::open(dir)?;
            let limit = flag("--limit").and_then(|v| v.parse().ok()).unwrap_or(50);
            let items = store.audit_recent(limit);
            if json_out {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else {
                for a in items {
                    println!("[{}] {} {} — {}", a.ts, a.actor, a.action, a.detail);
                }
            }
        }
        "export" => {
            let store = Store::open(dir)?;
            let filter = QueueFilter {
                status: flag("--status"),
                domain: flag("--domain"),
                source: flag("--source"),
                q: flag("--q"),
                sort: flag("--sort"),
                limit: flag("--limit").and_then(|v| v.parse().ok()).unwrap_or(10_000),
                offset: 0,
            };
            let (_, items) = store.queue_search(&filter);
            if flag("--format").as_deref() == Some("json") || json_out {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else {
                let esc = |v: &str| format!("\"{}\"", v.replace('"', "\"\""));
                println!("url,domain,status,depth,priority,attempts,source,updated_at,last_error");
                for r in items {
                    println!("{},{},{},{},{:.2},{},{},{},{}", esc(&r.url), esc(&r.domain), esc(&r.status), r.depth, r.priority, r.attempts, esc(&r.source), r.updated_at, esc(&r.last_error));
                }
            }
        }
        "tick" => {
            let server = flag("--server").unwrap_or_else(|| "http://127.0.0.1:5000".into());
            let mut body = serde_json::json!({});
            if let Some(b) = flag("--batch").and_then(|v| v.parse::<usize>().ok()) {
                body["batch"] = serde_json::json!(b);
            }
            if has("--force") {
                body["force"] = serde_json::json!(true);
            }
            let mut req = reqwest::Client::new()
                .post(format!("{}/api/v1/admin/crawl/tick", server.trim_end_matches('/')))
                .json(&body);
            let token = flag("--token")
                .or_else(|| std::env::var("BEGARD_ADMIN_PASSWORD").ok())
                .or_else(|| std::env::var("BEGARD_ADMIN_TOKEN").ok())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| begard::crawl_admin::DEFAULT_ADMIN_PASSWORD.to_string());
            req = req.header("X-Admin-Token", token);
            let resp = req.send().await?;
            let status = resp.status();
            let text = resp.text().await?;
            if json_out {
                println!("{text}");
            } else if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(msg) = v.get("report").and_then(|r| r.get("message")).and_then(|m| m.as_str()) {
                    println!("{status}: {msg}");
                    if let Some(r) = v.get("report") {
                        println!("attempted={} added_docs={} added_pages={} recrawled={} failed={} seeded_queue={} seeded_pages={} queue_pending={}",
                            r.get("attempted").and_then(|x| x.as_u64()).unwrap_or(0),
                            r.get("added_docs").and_then(|x| x.as_u64()).unwrap_or(0),
                            r.get("added_pages").and_then(|x| x.as_u64()).unwrap_or(0),
                            r.get("recrawled").and_then(|x| x.as_u64()).unwrap_or(0),
                            r.get("failed").and_then(|x| x.as_u64()).unwrap_or(0),
                            r.get("seeded_queue").and_then(|x| x.as_u64()).unwrap_or(0),
                            r.get("seeded_pages").and_then(|x| x.as_u64()).unwrap_or(0),
                            r.get("queue_pending").and_then(|x| x.as_u64()).unwrap_or(0),
                        );
                    }
                } else {
                    println!("{status}: {text}");
                }
            } else {
                println!("{status}: {text}");
            }
        }
        _ => {
            println!("usage: begard crawl-admin <status|queue|add|requeue|delete|boost|set-depth|delete-domain|requeue-domain|purge-domain|retry-failed|clear-failed|clear-crawled|reset-in-progress|drop-indexed|pause|resume|control|discovery|result-agent|clear-cache|audit|export|tick> ...");
            println!("  status [--json]");
            println!("  queue [--status S] [--source S] [--domain D] [--q TEXT] [--sort priority|updated|attempts|url|domain] [--limit N] [--offset N] [--json]");
            println!("  add <url...> [--file FILE] [--priority P] [--depth D] [--source S] [--no-requeue]");
            println!("  control [--interval S] [--batch N] [--window N] [--max-pending N] [--max-discovery N] [--auto on|off] [--recrawl on|off] [--follow on|off] [--discovery on|off] [--safe-search-forced on|off] [--allow a,b] [--block a,b] [--json]");
            println!("          [--search-agent on|off|default] [--ai-sort on|off|default] [--web-fetch on|off|default] [--rescue on|off|default] [--sorter-agent on|off|default] [--finder-helper-agent on|off|default] [--result-agent on|off|default]");
            println!("  discovery [--run] [--server URL] [--token T] [--json]   (keyless ddgs web search; no API key)");
            println!("  result-agent [--run] [--server URL] [--token T] [--json]   (unified result-quality/sorting agent; deterministic fallback when LLMs off)");
            println!("  clear-cache [--json]   (clear AI overview, AI-sort assessment and rescue-cooldown rows from ai_cache)");
            println!("  export [--format csv|json] [--status S] [--domain D] [--source S]");
            println!("  tick [--batch N] [--force] [--server URL] [--token T]");
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    begard::config::load_dotenv();
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("serve");
    let dir = data_dir(&args);

    match cmd {
        "crawl-admin" | "admin" => {
            crawl_admin_cmd(&args, &dir).await?;
        }
        "serve" => {
            let addr = arg(&args, "--addr").cloned().unwrap_or_else(|| "127.0.0.1:5000".into());
            let has_flag = |name: &str| args.iter().any(|a| a == name);
            // Per-agent switches. Every agent is OFF by default; each can be
            // enabled or disabled explicitly for this run. An explicit `--no-*`
            // wins over the matching `--*` and an `.env` value.
            let sorter_flag = if has_flag("--no-sorter-agent") {
                Some(false)
            } else if has_flag("--sorter-agent") {
                Some(true)
            } else {
                None
            };
            if let Some(on) = sorter_flag {
                std::env::set_var("SORTER_AGENT_ENABLED", if on { "1" } else { "0" });
                if !on {
                    // Disabling the sorter worker must also stop its
                    // translation-only background loop for this run.
                    std::env::set_var("BEGARD_AUTO_LEXICON", "0");
                }
            }
            if has_flag("--no-auto-lexicon") {
                std::env::set_var("BEGARD_AUTO_LEXICON", "0");
            }
            // User-facing AI (AI Overview + AI Mode) is controlled by
            // `--search-agent` / `--no-search-agent`; `--ai-agent` remains an
            // alias for backward compatibility.
            let search_flag = if has_flag("--no-search-agent") || has_flag("--no-ai-agent") {
                Some(false)
            } else if has_flag("--search-agent") || has_flag("--ai-agent") {
                Some(true)
            } else {
                None
            };
            if let Some(on) = search_flag {
                std::env::set_var("AI_AGENT_ENABLED", if on { "1" } else { "0" });
            }
            // Optional AI `web_fetch` tool (precise/news page fetches with
            // SSRF protection). Explicit `--no-web-fetch` wins over env.
            if has_flag("--no-web-fetch") {
                std::env::set_var("AI_AGENT_WEB_FETCH", "0");
            } else if has_flag("--web-fetch") {
                std::env::set_var("AI_AGENT_WEB_FETCH", "1");
            }
            // UI "AI sorting" option (top-50 JSON re-rank after search).
            if has_flag("--no-ai-sort") {
                std::env::set_var("AI_AGENT_SORT_ENABLED", "0");
            } else if has_flag("--ai-sort") {
                std::env::set_var("AI_AGENT_SORT_ENABLED", "1");
            }
            // Legacy finder-helper for the sorter/index-management agent.
            let finder_flag = if has_flag("--no-finder-helper-agent") {
                Some(false)
            } else if has_flag("--finder-helper-agent") {
                Some(true)
            } else {
                None
            };
            if let Some(on) = finder_flag {
                std::env::set_var("FINDER_HELPER_AGENT_ENABLED", if on { "1" } else { "0" });
            }
            // Unified result-quality/sorting background agent. Off by default;
            // explicit `--no-result-agent` wins over `--result-agent`/env.
            let result_flag = if has_flag("--no-result-agent") {
                Some(false)
            } else if has_flag("--result-agent") {
                Some(true)
            } else {
                None
            };
            if let Some(on) = result_flag {
                std::env::set_var("RESULT_AGENT_ENABLED", if on { "1" } else { "0" });
            }
            // Crawler worker pool overrides (default 20 = 5 new-site + 10
            // main-section + 5 misc/page workers).
            for key in [
                "CRAWLER_WORKERS",
                "CRAWLER_NEW_SITE_WORKERS",
                "CRAWLER_MAIN_SECTION_WORKERS",
                "CRAWLER_MISC_PAGE_WORKERS",
            ] {
                if let Some(v) = arg(&args, &format!("--{}", key.to_lowercase().replace('_', "-"))) {
                    std::env::set_var(key, v);
                }
            }
            let docs = load_docs(&dir);
            let n = docs.len();
            let index = Index::from_docs(docs);
            let vocab = index.vocabulary_len();
            let state = Arc::new(AppState::new(index, dir));
            let env_enabled = std::env::var("BEGARD_AUTO_CRAWL")
                .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
                .unwrap_or(true);
            let auto_enabled = env_enabled && !args.iter().any(|a| a == "--no-auto-crawl");
            state
                .auto_crawl
                .store(auto_enabled, std::sync::atomic::Ordering::Relaxed);
            begard::server::start_reload_watcher(state.clone());
            let interval = arg(&args, "--auto-crawl-interval")
                .and_then(|s| s.parse().ok())
                .unwrap_or(10u64);
            let worker_pool = state.crawler_workers.workers.max(1);
            let batch = arg(&args, "--auto-crawl-batch")
                .and_then(|s| s.parse().ok())
                .unwrap_or(worker_pool);
            // Always run the control-aware loop; it checks state.auto_crawl and
            // the persisted CrawlControl (pause/auto/interval/batch) live so
            // the admin panel, CLI and TUI can enable/disable it at runtime.
            {
                let stored_control = state
                    .store
                    .lock()
                    .map(|st| begard::crawl_admin::CrawlControl::load(&st))
                    .unwrap_or_default();
                if !stored_control.auto_enabled {
                    state
                        .auto_crawl
                        .store(false, std::sync::atomic::Ordering::Relaxed);
                }
            }
            let sorter_on = state.sorter.config.enabled;
            let auto_lex = state.sorter.config.auto_lexicon;
            let sorter_interval = state.sorter.config.interval_secs;
            let ai_on = state.ai.enabled();
            let ai_model = state.ai.config.model.clone();
            let finder_on = state.finder_helper.enabled();
            let finder_interval = state.finder_helper.config.interval_secs;
            let result_on = state.result_agent_config.enabled;
            let result_interval = state.result_agent_config.interval_secs;
            // Single unified starter for all non-chat background agents
            // (crawler, discovery, sorter, finder-helper, result-sort); every
            // agent is optional and has a deterministic fallback.
            begard::server::start_background_agents(state.clone(), interval, batch);
            let listener = tokio::net::TcpListener::bind(&addr).await?;
            println!(
                "Begard v2 serving on http://{addr} with {n} docs, {vocab} learned words; auto-crawl {} (every {interval}s, {batch} workers: {}/{}/{} new-site/main-section/misc-page); sorter-agent {} (auto-lexicon {}, every {}s, model {}); result-sort-agent {} (every {}s, max {} queries, rescue ≤{} pages / ≥{} results); search-agent {} (model {}, sources {}, style {}, web-fetch {}, ai-sort {}); finder-helper-agent {} (every {}s, max {} models); unified agents: /api/v1/agents",
                if auto_enabled { "on" } else { "off" },
                state.crawler_workers.new_site,
                state.crawler_workers.main_section,
                state.crawler_workers.misc_page,
                if sorter_on { "on" } else { "off" },
                if auto_lex { "on" } else { "off" },
                sorter_interval,
                state.sorter.config.model,
                if result_on { "on" } else { "off" },
                result_interval,
                state.result_agent_config.max_queries,
                state.ai.config.rescue_max_pages,
                state.ai.config.rescue_min_results,
                if ai_on { "on" } else { "off" },
                ai_model,
                state.ai.config.max_sources,
                state.ai.config.style,
                if state.ai.config.web_fetch { "on" } else { "off" },
                if state.ai.config.ai_sort { "on" } else { "off" },
                if finder_on { "on" } else { "off" },
                finder_interval,
                state.finder_helper.config.max_models
            );
            axum::serve(listener, begard::server::router(state)).await?;
        }
        "seed-demo" => {
            let docs = demo_docs();
            save_docs(&dir, &docs)?;
            println!("Seeded {} demo docs into {}", docs.len(), dir.display());
        }
        "crawl" => {
            let url = args.get(2).ok_or("usage: begard crawl <url> [--data DIR]")?;
            let mut docs = load_docs(&dir);
            let next_id = docs.iter().map(|d| d.id + 1).max().unwrap_or(0);
            let mut doc = crawler::crawl_url(&crawler::http_client(), url, next_id).await?;
            // Upsert by final URL: re-crawling refreshes an existing page
            // instead of duplicating it in the index.
            if let Some(pos) = docs.iter().position(|d| d.url == doc.url) {
                doc.id = docs[pos].id;
                println!("Updated: {} — {}", doc.title, doc.url);
                docs[pos] = doc;
            } else {
                println!("Indexed: {} — {}", doc.title, doc.url);
                docs.push(doc);
            }
            save_docs(&dir, &docs)?;
        }
        "crawl-site" => {
            let url = args.get(2).ok_or("usage: begard crawl-site <url> [--mode 1-4|--discover] [--max-pages N] [--depth N] [--delay-ms N] [--max-new-sites N] [--data DIR]")?;
            let mut docs = load_docs(&dir);
            // Modes mirror the original start.py: 1 internal-first, 2 equal,
            // 3 discover new sites, 4 recrawl known sites first.
            let mode: u8 = if args.iter().any(|a| a == "--discover") {
                3
            } else {
                arg(&args, "--mode").and_then(|s| s.parse().ok()).unwrap_or(1)
            };
            let cfg = crawler::CrawlConfig {
                max_pages: arg(&args, "--max-pages").and_then(|s| s.parse().ok()).unwrap_or(30),
                max_depth: arg(&args, "--depth").and_then(|s| s.parse().ok()).unwrap_or(2),
                same_host_only: mode == 1,
                delay_ms: arg(&args, "--delay-ms").and_then(|s| s.parse().ok()).unwrap_or(700),
                mode,
                max_new_sites: arg(&args, "--max-new-sites").and_then(|s| s.parse().ok()).unwrap_or(5),
                known_domains: docs.iter().map(|d| d.domain.trim_start_matches("www.").to_string()).collect(),
                known_urls: docs.iter().map(|d| d.url.clone()).collect(),
                use_sitemap: !args.iter().any(|a| a == "--no-sitemap"),
                use_feeds: !args.iter().any(|a| a == "--no-feeds"),
                max_sitemaps: arg(&args, "--max-sitemaps").and_then(|s| s.parse().ok()).unwrap_or(8),
                respect_nofollow: args.iter().any(|a| a == "--respect-nofollow"),
                max_links_per_page: arg(&args, "--max-links").and_then(|s| s.parse().ok()).unwrap_or(250),
                deep: false,
                max_pages_per_section: arg(&args, "--max-per-section").and_then(|s| s.parse().ok()).unwrap_or(0),
            };
            let start_id = docs.iter().map(|d| d.id + 1).max().unwrap_or(0);
            println!("Crawling {url} mode={mode} (max {} pages, depth {}, delay {}ms, max-new-sites {})…", cfg.max_pages, cfg.max_depth, cfg.delay_ms, cfg.max_new_sites);
            let new_docs = crawler::crawl_site(&crawler::http_client(), url, start_id, &cfg, |line| {
                println!("{line}");
            })
            .await?;
            let fetched = new_docs.len();
            docs.extend(new_docs);
            save_docs(&dir, &docs)?;
            println!("Done: {fetched} new pages indexed (total {}).", docs.len());
        }
        "crawl-seeds" => {
            // Seed list: seeds/sites.txt by default (override with --file).
            let file = arg(&args, "--file")
                .cloned()
                .unwrap_or_else(|| "seeds/sites.txt".to_string());
            let max_sites: usize = arg(&args, "--max-sites").and_then(|s| s.parse().ok()).unwrap_or(5);
            // Same start.py modes as crawl-site; --discover (= mode 3) finds
            // NEW sites from seed pages' outbound links while crawling feeds.
            let mode: u8 = if args.iter().any(|a| a == "--discover") {
                3
            } else {
                arg(&args, "--mode").and_then(|s| s.parse().ok()).unwrap_or(1)
            };
            let base_cfg = crawler::CrawlConfig {
                max_pages: arg(&args, "--max-pages").and_then(|s| s.parse().ok()).unwrap_or(5),
                max_depth: arg(&args, "--depth").and_then(|s| s.parse().ok()).unwrap_or(1),
                same_host_only: mode == 1,
                delay_ms: arg(&args, "--delay-ms").and_then(|s| s.parse().ok()).unwrap_or(700),
                mode,
                max_new_sites: arg(&args, "--max-new-sites").and_then(|s| s.parse().ok()).unwrap_or(3),
                use_sitemap: !args.iter().any(|a| a == "--no-sitemap"),
                ..Default::default()
            };
            let text = std::fs::read_to_string(&file)
                .map_err(|e| format!("cannot read seed file {file}: {e}"))?;
            let seeds: Vec<String> = text
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| l.starts_with("http"))
                .collect();
            println!("{} seed URLs from {file}; crawling up to {max_sites} new sites ({} pages each, depth {}, mode {mode}, max-new-sites {})…", seeds.len(), base_cfg.max_pages, base_cfg.max_depth, base_cfg.max_new_sites);
            let workers: usize = arg(&args, "--workers").and_then(|s| s.parse().ok()).unwrap_or(1);
            if workers > 1 {
                // Concurrent path: one independent homepage/site crawl per
                // worker, short timeout, atomic batched saves for hot-reload.
                let timeout = arg(&args, "--timeout").and_then(|s| s.parse().ok()).unwrap_or(8u64);
                bulk_crawl_seeds(&dir, &seeds, workers.min(128), base_cfg.clone(), timeout, max_sites).await?;
                return Ok(());
            }

            let mut docs = load_docs(&dir);
            let mut done_sites = 0usize;
            for url in &seeds {
                if done_sites >= max_sites {
                    break;
                }
                let host = url
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_start_matches("www.")
                    .split('/')
                    .next()
                    .unwrap_or("")
                    .to_string();
                if docs.iter().any(|d| d.domain.trim_start_matches("www.") == host) {
                    println!("skip already-indexed: {url}");
                    continue;
                }
                println!("— seed: {url}");
                let start_id = docs.iter().map(|d| d.id + 1).max().unwrap_or(0);
                // Refresh known sets per site so pages/sites found earlier in
                // this run are expanded-only / skipped, never duplicated.
                let cfg = crawler::CrawlConfig {
                    known_domains: docs.iter().map(|d| d.domain.trim_start_matches("www.").to_string()).collect(),
                    known_urls: docs.iter().map(|d| d.url.clone()).collect(),
                    ..base_cfg.clone()
                };
                match crawler::crawl_site(&crawler::http_client(), url, start_id, &cfg, |line| {
                    println!("  {line}");
                })
                .await
                {
                    Ok(new_docs) => {
                        let n = new_docs.len();
                        docs.extend(new_docs);
                        save_docs(&dir, &docs)?;
                        println!("  indexed {n} pages (total {})", docs.len());
                        done_sites += 1;
                    }
                    Err(e) => println!("  failed: {e}"),
                }
            }
            println!("Done: {done_sites} new sites (total {} docs).", docs.len());
        }
        "index-site" => {
            // Deep, priority-ordered site indexer: homepage + recursive
            // sitemap + RSS/Atom feeds + section hubs + pagination, with
            // near-duplicate suppression and optional per-section budgets.
            let url = args
                .get(2)
                .ok_or("usage: begard index-site <url> [--max-pages N] [--depth N] [--delay-ms N] [--max-sitemaps N] [--max-per-section N] [--no-sitemap] [--no-feeds] [--grounded] [--data DIR]")?;
            let cfg = crawler::CrawlConfig {
                max_pages: arg(&args, "--max-pages").and_then(|s| s.parse().ok()).unwrap_or(50),
                max_depth: arg(&args, "--depth").and_then(|s| s.parse().ok()).unwrap_or(4),
                same_host_only: true,
                delay_ms: arg(&args, "--delay-ms").and_then(|s| s.parse().ok()).unwrap_or(200),
                mode: 1,
                max_new_sites: 0,
                known_domains: HashSet::new(),
                known_urls: HashSet::new(),
                use_sitemap: !args.iter().any(|a| a == "--no-sitemap"),
                use_feeds: !args.iter().any(|a| a == "--no-feeds"),
                max_sitemaps: arg(&args, "--max-sitemaps").and_then(|s| s.parse().ok()).unwrap_or(16),
                respect_nofollow: args.iter().any(|a| a == "--respect-nofollow"),
                max_links_per_page: arg(&args, "--max-links").and_then(|s| s.parse().ok()).unwrap_or(300),
                deep: true,
                max_pages_per_section: arg(&args, "--max-per-section").and_then(|s| s.parse().ok()).unwrap_or(0),
            };
            let mut docs = load_docs(&dir);
            let start_id = docs.iter().map(|d| d.id + 1).max().unwrap_or(0);
            println!(
                "Deep indexing {url} (max {} pages, depth {}, delay {}ms, {} sitemaps, feeds {})…",
                cfg.max_pages,
                cfg.max_depth,
                cfg.delay_ms,
                cfg.max_sitemaps,
                if cfg.use_feeds { "on" } else { "off" }
            );
            let got = crawler::crawl_site_deep(&crawler::http_client(), url, start_id, &cfg, |line| {
                println!("  {line}");
            })
            .await?;
            let fetched = got.len();
            let mut updated = 0usize;
            for mut d in got {
                let canon = crawler::canonicalize_url(&d.url).unwrap_or_else(|| d.url.clone());
                if let Some(pos) = docs.iter().position(|x| {
                    x.url == d.url
                        || crawler::canonicalize_url(&x.url).unwrap_or_else(|| x.url.clone()) == canon
                }) {
                    d.id = docs[pos].id;
                    docs[pos] = d;
                    updated += 1;
                } else {
                    d.id = docs.iter().map(|x| x.id + 1).max().unwrap_or(0);
                    docs.push(d);
                }
            }
            save_docs(&dir, &docs)?;
            println!(
                "Index-site done: {fetched} pages fetched ({updated} refreshed), {} docs total.",
                docs.len()
            );
        }
        "frontier" => {
            // Inspect/retry the persistent crawl frontier.
            let store = Store::open(&dir)?;
            if args.iter().any(|a| a == "--retry-failed") {
                let n = store.queue_retry_failed();
                println!("Requeued {n} failed frontier URLs.");
            }
            let counts = store.queue_counts();
            println!(
                "frontier: pending={} in_progress={} crawled={} failed={} seen={}",
                counts.pending,
                counts.in_progress,
                counts.crawled,
                counts.failed,
                store.seen_count()
            );
            let status = arg(&args, "--status").map(|s| s.as_str());
            let limit: usize = arg(&args, "--limit").and_then(|s| s.parse().ok()).unwrap_or(20);
            for item in store.queue_list(status, limit) {
                println!(
                    "{:.1}	d{}	{}	{}",
                    item.priority, item.depth, item.source, item.url
                );
            }
        }
        "discover" => {
            // Find new sites from the outbound links of already-indexed pages.
            let cfg = crawler::DiscoverConfig {
                max_new_sites: arg(&args, "--max-new-sites").and_then(|s| s.parse().ok()).unwrap_or(10),
                max_pages_per_site: arg(&args, "--max-pages").and_then(|s| s.parse().ok()).unwrap_or(3),
                depth: arg(&args, "--depth").and_then(|s| s.parse().ok()).unwrap_or(1),
                delay_ms: arg(&args, "--delay-ms").and_then(|s| s.parse().ok()).unwrap_or(500),
                max_fetch: arg(&args, "--max-fetch").and_then(|s| s.parse().ok()).unwrap_or(0),
            };
            let mut docs = load_docs(&dir);
            println!("Discovering new sites from {} indexed pages (max {} new sites, {} pages/site)…", docs.len(), cfg.max_new_sites, cfg.max_pages_per_site);
            let new_docs = crawler::discover_new_sites(&crawler::http_client(), &mut docs, &cfg, |line| {
                println!("{line}");
            })
            .await?;
            let founded = new_docs.len();
            docs.extend(new_docs);
            save_docs(&dir, &docs)?;
            println!("Done: {founded} pages from new sites indexed (total {} docs).", docs.len());
        }
        "purge-domain" => {
            let dom = args.get(2).ok_or("usage: begard purge-domain <domain> [--data DIR]")?;
            let dom = dom.trim_start_matches("www.");
            let mut docs = load_docs(&dir);
            let before = docs.len();
            docs.retain(|d| d.domain != dom);
            for (i, d) in docs.iter_mut().enumerate() {
                d.id = i;
            }
            save_docs(&dir, &docs)?;
            println!("Purged {} docs for {dom} ({} -> {} remaining).", before - docs.len(), before, docs.len());
        }
        "lexicon" => {
            let mut lex = begard::lexicon::Lexicon::load_runtime();
            let words: Vec<String> = arg(&args, "--grow")
                .map(|s| s.split(',').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect())
                .unwrap_or_default();
            if !words.is_empty() {
                let cfg = begard::config::SorterConfig::from_env();
                let agent = begard::sorter::SorterAgent::new(cfg);
                let client = crawler::http_client();
                // Reuse the same enrichment cycle as the server: sorter agent
                // (if enabled) + keyless translation providers.
                let r = agent.grow_words_cycle(&mut lex, &words, &client).await;
                println!(
                    "grow: requested={} agent={} translated={} added={} errors={}",
                    r.requested,
                    r.agent_entries,
                    r.translated,
                    r.added,
                    r.errors.len()
                );
                for w in &r.words {
                    println!(
                        "  {} => tr [{}] syn [{}] rel [{}] topic {} meaning {}",
                        w.term,
                        w.translations.join(", "),
                        w.synonyms.join(", "),
                        w.related.join(", "),
                        w.topic,
                        w.meaning
                    );
                }
                if let Err(e) = lex.save_if_dirty() {
                    eprintln!("lexicon save failed: {e}");
                }
            }
            if let Some(term) = arg(&args, "--term") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "term": begard::lexicon::canonical_key(term),
                        "entry": lex.get(term),
                        "expansions": lex.expansions(term),
                        "related": lex.related(term),
                    }))?
                );
            } else {
                let stats = lex.stats();
                println!("{}", serde_json::to_string_pretty(&stats)?);
                let limit: usize = arg(&args, "--limit").and_then(|s| s.parse().ok()).unwrap_or(20);
                let mut auto_entries: Vec<_> = lex
                    .entries
                    .iter()
                    .filter(|(_, e)| e.source != "seed")
                    .collect();
                auto_entries.truncate(limit);
                for (k, v) in auto_entries {
                    println!("{k}: tr {:?} syn {:?} topic {}", v.translations, v.synonyms, v.topic);
                }
            }
        }
        "topics" => {
            let docs = load_docs(&dir);
            let lex = begard::lexicon::Lexicon::load_runtime();
            let path = begard::topics::topics_path(&dir);
            let previous = begard::topics::TopicsStore::load(&path);
            let fresh = begard::topics::build_site_topics(&docs, &lex);
            let merged = begard::topics::merge_profiles(fresh, &previous);
            merged.save(&path)?;
            if let Some(dom) = arg(&args, "--domain") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "profile": merged.for_domain(dom),
                    }))?
                );
            } else {
                let limit: usize = arg(&args, "--limit").and_then(|s| s.parse().ok()).unwrap_or(20);
                let mut profiles: Vec<_> = merged.sites.values().collect();
                profiles.sort_by(|a, b| b.pages.cmp(&a.pages).then_with(|| a.domain.cmp(&b.domain)));
                println!("sites: {}", merged.sites.len());
                for p in profiles.into_iter().take(limit) {
                    println!(
                        "{}\t{} pages\ttopics {:?}\tkeywords {:?}\tsummary {}",
                        p.domain,
                        p.pages,
                        p.topics.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>(),
                        p.keywords.iter().take(5).collect::<Vec<_>>(),
                        p.summary
                    );
                }
            }
        }
        "sorter" => {
            let docs = load_docs(&dir);
            let index = Index::from_docs(docs);
            let state = Arc::new(AppState::new(index, dir));
            let batch = arg(&args, "--batch").and_then(|s| s.parse().ok()).unwrap_or(8usize);
            let sites = arg(&args, "--sites").and_then(|s| s.parse().ok()).unwrap_or(2usize);
            let words: Option<Vec<String>> = arg(&args, "--words")
                .or_else(|| arg(&args, "--word"))
                .map(|raw| raw.split(',').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect());
            let report = begard::server::sorter_tick(&state, batch, words, sites).await;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        "finder-helper" => {
            let docs = load_docs(&dir);
            let index = Index::from_docs(docs);
            let state = Arc::new(AppState::new(index, dir));
            if arg(&args, "--run").is_some() || args.iter().any(|a| a == "--run") {
                let report = begard::server::finder_helper_tick(&state).await;
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                let status = state
                    .finder_helper_status
                    .lock()
                    .map(|s| serde_json::to_value(&*s).unwrap_or_default())
                    .unwrap_or_default();
                let (models, benchmarks, suggestions) = {
                    let store = state.store.lock().map_err(|_| "store lock poisoned")?;
                    (
                        store.finder_models(64),
                        store.finder_benchmarks(32),
                        store.finder_suggestions(),
                    )
                };
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "status": status,
                        "config": state.finder_helper.config.public_info(),
                        "models": models,
                        "benchmarks": benchmarks,
                        "suggestions": suggestions,
                    }))?
                );
            }
        }
        "result-agent" | "result-sort" => {
            let docs = load_docs(&dir);
            let index = Index::from_docs(docs);
            let state = Arc::new(AppState::new(index, dir));
            let report = begard::server::result_agent_tick(&state, true).await;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        "clear-cache" | "clear-ai-cache" => {
            let store = Store::open(&dir)?;
            let removed = store.clear_ai_cache();
            println!("cleared {removed} AI overview/sort/rescue cache rows ({} left)", store.ai_cache_count());
        }
        "stats" => {
            let docs = load_docs(&dir);
            let ix = Index::from_docs(docs);
            println!("docs: {}", ix.len());
            println!("learned vocabulary: {}", ix.vocabulary_len());
            println!("learned associations: {}", ix.learned_edge_count());
            let total_chars: usize = ix.docs().iter().map(|d| d.body.chars().count()).sum();
            println!("total body chars: {total_chars}");
            for (dom, n) in ix.domain_counts() {
                println!("  {dom}: {n}");
            }
        }
        "list" => {
            let docs = load_docs(&dir);
            let limit: usize = arg(&args, "--limit").and_then(|s| s.parse().ok()).unwrap_or(20);
            for d in docs.iter().take(limit) {
                println!("[{}] {} — {}", d.id, d.title, d.url);
            }
        }
        "search" => {
            let q = args.get(2).ok_or("usage: begard search <query> [--data DIR]")?;
            let ix = Index::from_docs(load_docs(&dir));
            let hits = ix.search(q, 10);
            if hits.is_empty() {
                println!("no results");
            }
            for (i, score) in hits {
                let d = &ix.docs()[i];
                println!("{score:.3}\t{}\t{}", d.title, d.url);
            }
        }
        _ => {
            eprintln!("usage: begard <serve|seed-demo|crawl <url>|crawl-site <url>|index-site <url>|crawl-seeds|discover|frontier|crawl-admin ...|purge-domain <domain>|search <query>|lexicon|topics|sorter|finder-helper|result-agent|clear-cache|stats|list> [--addr A] [--data DIR] [--file FILE] [--max-sites N] [--max-pages N] [--depth N] [--delay-ms N] [--limit N] [--mode 1-4|--discover] [--no-sitemap] [--max-new-sites N] [--max-fetch N] [--no-auto-crawl] [--auto-crawl-interval SECS] [--auto-crawl-batch N] [--sorter-agent|--no-sorter-agent] [--no-auto-lexicon] [--search-agent|--no-search-agent] [--web-fetch|--no-web-fetch] [--ai-sort|--no-ai-sort] [--finder-helper-agent|--no-finder-helper-agent] [--result-agent|--no-result-agent] (legacy aliases: --ai-agent|--no-ai-agent)");
            std::process::exit(2);
        }
    }
    Ok(())
}
