//! HTTP crawler: robots.txt respect (simple group), HTML fetch,
//! readability-ish extraction (title/meta/headings/body/links),
//! producing indexable `Doc`s. JS rendering is a later phase (REBUILD A40).

use crate::crawl_policy::{self, LinkMeta, RobotsRules};
use crate::index::Doc;
use scraper::{Html, Selector};
use std::collections::HashMap;
use std::sync::OnceLock;
use tokio::sync::Mutex;

/// Hard cap on bytes read from one HTML response. Bodies are streamed in
/// chunks and truncated at this cap so 500 concurrent requests cannot spike
/// RSS; most Persian sites are well below 1MB of HTML.
pub const MAX_RESPONSE_BYTES: usize = 1_000_000;

/// Stream a response body in chunks, stopping at `max` bytes instead of
/// buffering the full (possibly huge) response in memory first.
async fn read_body_limited(mut resp: reqwest::Response, max: usize) -> Result<Vec<u8>, String> {
    let mut buf: Vec<u8> = Vec::with_capacity(32 * 1024);
    while let Some(chunk) = resp.chunk().await.map_err(|e| describe_reqwest_err(&e))? {
        if buf.len() >= max {
            break;
        }
        let take = (max - buf.len()).min(chunk.len());
        buf.extend_from_slice(&chunk[..take]);
        if buf.len() >= max {
            break;
        }
    }
    Ok(buf)
}

pub struct Extracted {
    pub title: String,
    pub meta_desc: String,
    pub headings: String,
    pub body: String,
    pub links: Vec<String>,
    /// Links with anchor text, rel attributes and nav-chrome context.
    pub links_meta: Vec<LinkMeta>,
    /// `<link rel="canonical">` resolved against the page URL.
    pub canonical: Option<String>,
    /// `<meta name="robots" content="noindex">` or response X-Robots-Tag.
    pub noindex: bool,
    pub nofollow: bool,
    /// RSS/Atom feeds advertised by the page.
    pub feeds: Vec<String>,
    /// URLs found inside JSON-LD blocks (articles, items, breadcrumbs).
    pub jsonld_urls: Vec<String>,
    /// og:title (fallback when <title> is empty/boilerplate)
    pub og_title: String,
    /// article:published_time / publishdate meta, empty when absent
    pub published_at: String,
}

/// Cheap language guess: majority script of alphabetic chars.
/// Returns "fa" for Persian/Arabic script (sub-classification is a later phase),
/// "en" for Latin, "" when undetectable.
pub fn detect_lang(text: &str) -> String {
    let mut arabic = 0usize;
    let mut latin = 0usize;
    for c in text.chars() {
        if ('\u{0600}'..='\u{06FF}').contains(&c) {
            arabic += 1;
        } else if c.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    if arabic == 0 && latin == 0 {
        String::new()
    } else if arabic >= latin {
        "fa".to_string()
    } else {
        "en".to_string()
    }
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn sel(s: &str) -> Selector {
    Selector::parse(s).expect("static selector")
}

static SEL_TITLE: OnceLock<Selector> = OnceLock::new();
static SEL_META_DESC: OnceLock<Selector> = OnceLock::new();
static SEL_HEADING: OnceLock<Selector> = OnceLock::new();

/// Extract indexable fields from raw HTML. Pure function (unit-testable offline).
pub fn extract(html: &str, base_url: &str) -> Extracted {
    let doc = Html::parse_document(html);
    let mut title = doc
        .select(SEL_TITLE.get_or_init(|| sel("title")))
        .next()
        .map(|n| collapse_ws(&n.text().collect::<Vec<_>>().join(" ")))
        .unwrap_or_default();
    let og_title = doc
        .select(&sel("meta[property=\"og:title\"]"))
        .next()
        .and_then(|n| n.value().attr("content").map(|s| s.to_string()))
        .or_else(|| {
            doc.select(&sel("meta[name=\"twitter:title\"]"))
                .next()
                .and_then(|n| n.value().attr("content").map(|s| s.to_string()))
        })
        .unwrap_or_default();
    if title.is_empty() {
        title = og_title.clone();
    }
    let published_at = doc
        .select(&sel(
            "meta[property=\"article:published_time\"], meta[name=\"publishdate\"], \
             meta[name=\"pubdate\"], meta[name=\"date\"], meta[name=\"dc.date\"], \
             meta[itemprop=\"datePublished\"], meta[property=\"og:published_time\"], \
             meta[property=\"article:modified_time\"], meta[property=\"og:updated_time\"], \
             time[datetime]",
        ))
        .next()
        .and_then(|n| {
            n.value()
                .attr("content")
                .or_else(|| n.value().attr("datetime"))
                .map(|s| s.to_string())
        })
        .unwrap_or_default();
    let meta_desc = doc
        .select(SEL_META_DESC.get_or_init(|| sel("meta[name=description]")))
        .next()
        .and_then(|n| n.value().attr("content").map(|s| s.to_string()))
        .or_else(|| {
            doc.select(&sel("meta[property=\"og:description\"]"))
                .next()
                .and_then(|n| n.value().attr("content").map(|s| s.to_string()))
        })
        .or_else(|| {
            doc.select(&sel("meta[name=\"twitter:description\"]"))
                .next()
                .and_then(|n| n.value().attr("content").map(|s| s.to_string()))
        })
        .unwrap_or_default();
    let headings = doc
        .select(SEL_HEADING.get_or_init(|| sel("h1,h2,h3,h4")))
        .map(|n| n.text().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(" ");
    // Body text: prefer the semantic main content container (`<main>` /
    // `<article>`) when it is substantial, and otherwise fall back to `<body>`
    // while skipping scripts/styles and site chrome (`nav`/`footer`/`aside`).
    // This strips boilerplate so BM25F weights real page text instead of menus.
    fn collect_text(node: scraper::ElementRef<'_>, skip_chrome: bool) -> String {
        let mut out = Vec::new();
        for d in node.descendants() {
            if let scraper::Node::Text(t) = d.value() {
                let skip = d.ancestors().any(|a| match a.value() {
                    scraper::Node::Element(e) => match e.name() {
                        "script" | "style" | "noscript" => true,
                        "nav" | "footer" | "aside" => skip_chrome,
                        _ => false,
                    },
                    _ => false,
                });
                if !skip {
                    out.push(t.text.to_string());
                }
            }
        }
        collapse_ws(&out.join(" "))
    }
    let main_text = doc
        .select(&sel("main, article, [role=main]"))
        .map(|n| collect_text(n, true))
        .find(|t| t.chars().count() >= 240)
        .unwrap_or_default();
    let body = if !main_text.is_empty() {
        main_text
    } else {
        doc.select(&sel("body"))
            .next()
            .map(|n| collect_text(n, true))
            .unwrap_or_default()
    };
    let mut body: String = body
        .chars()
        .take(crate::index::MAX_DOC_BODY_CHARS)
        .collect();
    // MediaWiki pages include the interlanguage link list and chrome before
    // the article lead ("<title> 98 زبان Afrikaans … از ویکی‌پدیا …").
    // Drop that prefix so indexed text and snippets start at the article.
    if base_url.contains("wikipedia.org") || base_url.contains("wiktionary.org") {
        for marker in ["از ویکی‌پدیا، دانشنامهٔ آزاد", "از ویکی‌نبشته", "از ویکی‌واژه"] {
            if let Some(pos) = body.find(marker) {
                if pos > 24 {
                    body = body[pos..].to_string();
                }
                break;
            }
        }
    }

    let links_meta = crawl_policy::extract_links(html, base_url);
    let feeds = crawl_policy::extract_feed_urls(html, base_url);
    let canonical = crawl_policy::extract_canonical(html, base_url);
    let jsonld_urls = crawl_policy::extract_jsonld_urls(html, base_url);
    let (noindex, nofollow) = crawl_policy::parse_robots_meta(html);
    let mut links: Vec<String> = links_meta.iter().map(|l| l.url.clone()).collect();
    links.extend(jsonld_urls.iter().cloned());
    // Preserve document order (homepage links are priority-ordered by the
    // site itself); dedup keeping first occurrence.
    let mut seen = std::collections::HashSet::new();
    links.retain(|l| seen.insert(l.clone()));
    links.truncate(crate::index::MAX_DOC_OUTLINKS);
    Extracted {
        title,
        meta_desc,
        headings: collapse_ws(&headings),
        body,
        links,
        links_meta,
        canonical,
        noindex,
        nofollow,
        feeds,
        jsonld_urls,
        og_title,
        published_at,
    }
}

/// robots.txt pattern match (wildcard `*`, `$` end anchor) — policy wrapper.
#[allow(dead_code)]
fn robots_match(pattern: &str, target: &str) -> bool {
    crawl_policy::robots_match(pattern, target)
}

/// Raw robots.txt check (policy wrapper kept for tests/back-compat).
#[allow(dead_code)]
fn robots_allows(robots: &str, path_and_query: &str) -> bool {
    crawl_policy::robots_allows(robots, path_and_query)
}

static ROBOTS_CACHE: OnceLock<Mutex<HashMap<String, (String, std::time::Instant)>>> =
    OnceLock::new();

/// Fetch (or reuse cached) robots.txt for an origin. Cache TTL 10 minutes,
/// bounded to 2048 hosts so a long crawl cannot grow memory without limit.
async fn fetch_robots_cached(client: &reqwest::Client, origin: &str) -> String {
    let cache = ROBOTS_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let map = cache.lock().await;
        if let Some((text, at)) = map.get(origin) {
            if at.elapsed() < std::time::Duration::from_secs(600) {
                return text.clone();
            }
        }
    }
    // A slow/hanging robots.txt must never block a page fetch: cap it at
    // ~1.8s and treat misses/timeouts as "no rules" (cached for 10 minutes).
    let robots_url = format!("{origin}/robots.txt");
    if !crate::fetch::is_allowed_public_url_str(&robots_url) {
        return String::new();
    }
    let text = match tokio::time::timeout(
        std::time::Duration::from_millis(1800),
        async {
            match client.get(&robots_url).send().await {
                Ok(resp) if resp.status().is_success() => {
                    resp.text().await.unwrap_or_default()
                }
                _ => String::new(),
            }
        },
    )
    .await
    {
        Ok(t) => t,
        Err(_) => String::new(),
    };
    let mut map = cache.lock().await;
    if map.len() > 2048 {
        map.clear();
    }
    map.insert(origin.to_string(), (text.clone(), std::time::Instant::now()));
    text
}

/// Parsed robots rules for an origin (cached), with Begin's UA.
async fn robots_rules_for(client: &reqwest::Client, origin: &str) -> RobotsRules {
    let text = fetch_robots_cached(client, origin).await;
    crawl_policy::parse_robots(&text, "begardbot")
}

/// Result of one fetch: the indexable doc (if allowed), its outbound links,
/// and the link context used by the frontier scorer.
pub struct Fetched {
    pub doc: Doc,
    pub links: Vec<String>,
    pub links_meta: Vec<LinkMeta>,
    pub canonical: Option<String>,
    pub response_url: String,
    pub content_hash: u64,
    pub feeds: Vec<String>,
}

fn describe_reqwest_err(e: &reqwest::Error) -> String {
    let mut out = e.to_string();
    let mut src = std::error::Error::source(e);
    while let Some(x) = src {
        out.push_str(" <- ");
        out.push_str(&x.to_string());
        src = x.source();
    }
    out
}

async fn crawl_one(
    client: &reqwest::Client,
    url: &str,
    new_id: usize,
) -> Result<Fetched, String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| e.to_string())?;
    if !crate::fetch::is_allowed_public_url(&parsed) {
        return Err(format!("blocked private or unsupported URL: {url}"));
    }
    let origin = format!("{}://{}", parsed.scheme(), parsed.host_str().unwrap_or(""));
    let rules = robots_rules_for(client, &origin).await;
    let pq = match parsed.query() {
        Some(q) => format!("{}?{q}", parsed.path()),
        None => parsed.path().to_string(),
    };
    if !crawl_policy::robots_allows_policy(&rules, &pq) {
        return Err(format!("blocked by robots.txt: {url}"));
    }
    let resp = client
        .get(url)
        .header("User-Agent", "BegardBot/2.0 (+https://begard.example/crawler-policy)")
        .send()
        .await
        .map_err(|e| describe_reqwest_err(&e))?;
    let status = resp.status();
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS
        || status == reqwest::StatusCode::SERVICE_UNAVAILABLE
    {
        let retry = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("?");
        return Err(format!("rate-limited (HTTP {}; retry-after {retry}): {url}", status.as_u16()));
    }
    if !status.is_success() {
        return Err(format!("HTTP {} for {url}", status.as_u16()));
    }
    let x_robots = resp
        .headers()
        .get("x-robots-tag")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if !content_type.contains("text/html") && !content_type.contains("application/xhtml") {
        return Err(format!("non-HTML content-type: {content_type}"));
    }
    let final_url = resp.url().to_string();
    // Stream the response and cap it at MAX_RESPONSE_BYTES so a giant page can
    // never blow the crawler's memory budget across hundreds of workers.
    let bytes = read_body_limited(resp, MAX_RESPONSE_BYTES).await?;
    let html = String::from_utf8_lossy(&bytes).into_owned();
    drop(bytes);
    let mut ex = extract(&html, &final_url);
    drop(html);
    if ex.noindex || x_robots.contains("noindex") {
        return Err(format!("noindex directive: {url}"));
    }
    // Cap immediately in the crawler (not only when Index::from_docs loads)
    // so 500 in-flight results never carry multi-megabyte bodies.
    if ex.body.chars().count() > crate::index::MAX_DOC_BODY_CHARS {
        ex.body = ex
            .body
            .chars()
            .take(crate::index::MAX_DOC_BODY_CHARS)
            .collect();
    }
    // Honor rel=canonical when it stays on the same host so duplicate URLs
    // collapse to one indexed document (tracking/alias variants merge).
    let response_host = reqwest::Url::parse(&final_url)
        .ok()
        .and_then(|u| u.host_str().map(|s| s.trim_start_matches("www.").to_lowercase()))
        .unwrap_or_default();
    let canon_same_host = ex.canonical.as_ref().and_then(|c| {
        let cu = reqwest::Url::parse(c).ok()?;
        let ch = cu
            .host_str()?
            .trim_start_matches("www.")
            .to_lowercase();
        if ch == response_host {
            canonicalize_url(c)
        } else {
            None
        }
    });
    let doc_url = canon_same_host.clone().unwrap_or_else(|| final_url.clone());
    let domain = reqwest::Url::parse(&doc_url)
        .ok()
        .and_then(|u| u.host_str().map(|s| s.to_string()))
        .unwrap_or_default();
    let lang = detect_lang(&format!("{} {} {}", ex.title, ex.headings, ex.body));
    let links = ex.links.clone();
    let ch = crawl_policy::content_hash(&ex.body);
    let doc = Doc {
        id: new_id,
        url: doc_url,
        domain,
        title: ex.title,
        meta_desc: ex.meta_desc,
        headings: ex.headings,
        outlinks: links.clone(),
        body: ex.body,
        lang,
        published_at: ex.published_at,
        unsafe_flag: false,
    };
    // Do not index redirect/error/parking shells or empty JS app shells.
    if crate::index::is_low_value_doc(&doc) {
        return Err(format!("low-value page: {url}"));
    }
    Ok(Fetched {
        doc,
        links,
        links_meta: ex.links_meta,
        canonical: ex.canonical,
        response_url: final_url,
        content_hash: ch,
        feeds: ex.feeds,
    })
}

pub async fn crawl_url(client: &reqwest::Client, url: &str, new_id: usize) -> Result<Doc, String> {
    Ok(crawl_one(client, url, new_id).await?.doc)
}

#[derive(Debug, Clone)]
pub struct CrawlConfig {
    pub max_pages: usize,
    pub max_depth: usize,
    pub same_host_only: bool,
    pub delay_ms: u64,
    /// Crawl strategy mirroring the original `start.py` modes:
    /// 1 = internal links first, 2 = all links equal,
    /// 3 = discover new sites (external homepages first), 4 = recrawl known sites first.
    pub mode: u8,
    /// Cap on DISTINCT new external hosts enrolled per crawl run (mode 3 especially).
    pub max_new_sites: usize,
    /// Hosts already in the index (mode 4 prioritizes these).
    pub known_domains: std::collections::HashSet<String>,
    /// URLs already indexed: fetched to expand outbound links (site
    /// discovery) but not re-indexed and not counted against max_pages.
    pub known_urls: std::collections::HashSet<String>,
    /// Seed the BFS with same-host URLs from `/sitemap.xml` (fresh articles).
    pub use_sitemap: bool,
    /// Also discover RSS/Atom feeds (advertised + well-known paths).
    pub use_feeds: bool,
    /// Max sitemap files (index children included) fetched per crawl.
    pub max_sitemaps: usize,
    /// Skip links marked rel=nofollow (default false: penalize only).
    pub respect_nofollow: bool,
    /// Per-page outgoing link cap (frontier breadth control; 0 = unlimited).
    pub max_links_per_page: usize,
    /// Deep site-indexing mode: priority-ordered, near-duplicate suppression.
    pub deep: bool,
    /// Max pages per first-level path section in deep mode (0 = unlimited).
    pub max_pages_per_section: usize,
}

impl Default for CrawlConfig {
    fn default() -> Self {
        CrawlConfig {
            max_pages: 30,
            max_depth: 2,
            same_host_only: true,
            delay_ms: 700,
            mode: 1,
            max_new_sites: 5,
            known_domains: std::collections::HashSet::new(),
            known_urls: std::collections::HashSet::new(),
            use_sitemap: true,
            use_feeds: true,
            max_sitemaps: 8,
            respect_nofollow: false,
            max_links_per_page: 250,
            deep: false,
            max_pages_per_section: 0,
        }
    }
}

const JUNK_HOSTS: &[&str] = &[
    "x.com", "twitter.com", "facebook.com", "instagram.com", "linkedin.com",
    "youtube.com", "t.me", "telegram.me", "telegram.org", "whatsapp.com", "wa.me",
    "google.com", "goo.gl", "pinterest.com", "tiktok.com", "gap.im",
    "bit.ly", "tinyurl.com",
    // Infrastructure / analytics / CDN / schema hosts never worth indexing as
    // new sites (also rejects their subdomains, e.g. ir.linkedin.com).
    "w3.org", "schema.org", "googleapis.com", "gstatic.com", "googletagmanager.com",
    "google-analytics.com", "doubleclick.net", "cloudflare.com", "jquery.com",
    "bootstrapcdn.com", "fontawesome.com", "creativecommons.org", "gravatar.com",
    "wordpress.org", "w.org", "gmpg.org", "ogp.me",
];

fn host_key(host: &str) -> String {
    host.trim_start_matches("www.").to_lowercase()
}

/// Hosts that should never enter the crawl frontier or new-site candidates:
/// junk/social, dot-less pseudo-hosts, IP literals (incl. private LANs),
/// localhost, and internal/reserved names.
pub fn is_crawlable_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 || !host.contains('.') || host.contains(':') {
        return false;
    }
    if host.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    if host == "localhost"
        || JUNK_HOSTS
            .iter()
            .any(|j| host == *j || host.ends_with(&format!(".{j}")))
        || host.ends_with(".local")
        || host.ends_with(".localhost")
        || host.ends_with(".internal")
        || host.ends_with(".onion")
        || host.ends_with(".arpa")
    {
        return false;
    }
    // Reject sibling Wikimedia language/project subdomains (interlanguage
    // links) — they flood the index with tiny dictionary/homepage stubs.
    // Only the curated Persian Wikipedia host is allowed.
    const WIKI_BASES: &[&str] = &[
        "wikipedia.org", "wiktionary.org", "wikisource.org", "wikibooks.org",
        "wikiquote.org", "wikinews.org", "wikiversity.org", "wikivoyage.org",
        "wikimedia.org", "wikidata.org", "mediawiki.org",
    ];
    for base in WIKI_BASES {
        if host == *base || host.ends_with(&format!(".{base}")) {
            if host != "fa.wikipedia.org" {
                return false;
            }
        }
    }
    // Reject numeric TLD fragments ("1.2.3" / truncated IPv4 forms).
    let tld = host.rsplit('.').next().unwrap_or("");
    !tld.is_empty() && !tld.chars().all(|c| c.is_ascii_digit())
}

/// Extract page URLs from sitemap XML (`<loc>` entries), unescaping `&amp;`.
pub fn parse_sitemap_locs(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<loc>") {
        let after = &rest[start + 5..];
        let Some(end) = after.find("</loc>") else { break };
        let raw = after[..end].trim();
        let u = raw
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&#38;", "&");
        if u.starts_with("http://") || u.starts_with("https://") {
            out.push(u);
        }
        rest = &after[end + 6..];
    }
    out
}

/// Fetch sitemaps recursively (robots-declared + `/sitemap.xml` +
/// `/sitemap_index.xml`, following nested sitemap indexes up to
/// `max_sitemaps` files) and return ranked same-host page URLs.
async fn fetch_sitemap_links(
    client: &reqwest::Client,
    seed: &reqwest::Url,
    seed_host: &str,
    limit: usize,
    max_sitemaps: usize,
) -> Vec<String> {
    let mut origin_url = seed.clone();
    origin_url.set_path("");
    origin_url.set_query(None);
    origin_url.set_fragment(None);
    let origin = origin_url.to_string().trim_end_matches('/').to_string();

    let rules = robots_rules_for(client, &origin).await;
    let mut queue: Vec<String> = rules.sitemaps.clone();
    for p in ["/sitemap.xml", "/sitemap_index.xml"] {
        let u = format!("{origin}{p}");
        if !queue.contains(&u) {
            queue.push(u);
        }
    }
    let keep = |u: &str| -> Option<String> {
        let p = reqwest::Url::parse(u).ok()?;
        if host_key(p.host_str().unwrap_or("")) != seed_host {
            return None;
        }
        if crawl_policy::query_trap_reason(&p).is_some()
            || crawl_policy::path_trap_reason(&p).is_some()
            || crawl_policy::is_asset_extension(&p)
            || crawl_policy::is_utility_path(&p).is_some()
        {
            return None;
        }
        canonicalize_url(u)
    };

    let mut entries: Vec<crawl_policy::SitemapEntry> = Vec::new();
    let mut seen_sitemaps: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut processed = 0usize;
    let budget = max_sitemaps.max(1);
    let mut qi = 0usize;
    while qi < queue.len() && processed < budget {
        let sm = queue[qi].clone();
        qi += 1;
        if !seen_sitemaps.insert(sm.clone()) {
            continue;
        }
        processed += 1;
        if !crate::fetch::is_allowed_public_url_str(&sm) {
            continue;
        }
        let Ok(resp) = client.get(&sm).send().await else { continue };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(text) = resp.text().await else { continue };
        if !text.contains("<loc>") {
            continue;
        }
        let children = crawl_policy::parse_sitemap_index(&text);
        if !children.is_empty() {
            for child in children {
                if queue.len() >= budget * 4 {
                    break;
                }
                if let Ok(cu) = reqwest::Url::parse(&child) {
                    if host_key(cu.host_str().unwrap_or("")) == seed_host {
                        queue.push(child);
                    }
                }
            }
            continue;
        }
        for e in crawl_policy::parse_sitemap_entries(&text) {
            if let Some(loc) = keep(&e.loc) {
                entries.push(crawl_policy::SitemapEntry { loc, ..e });
                if entries.len() >= limit.saturating_mul(4) {
                    break;
                }
            }
        }
    }
    crawl_policy::rank_sitemap_entries(&mut entries);
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for e in entries {
        if seen.insert(e.loc.clone()) {
            out.push(e.loc);
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

/// Discover RSS/Atom feed entries: page-advertised feeds plus well-known
/// feed paths, parsed for article URLs on the same host.
async fn fetch_feed_links(
    client: &reqwest::Client,
    seed: &reqwest::Url,
    seed_host: &str,
    advertised: &[String],
    limit: usize,
) -> Vec<String> {
    let mut origin_url = seed.clone();
    origin_url.set_path("");
    origin_url.set_query(None);
    origin_url.set_fragment(None);
    let origin = origin_url.to_string().trim_end_matches('/').to_string();
    let feeds = crawl_policy::feed_candidates(&origin, advertised);
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for feed in feeds.into_iter().take(8) {
        if out.len() >= limit {
            break;
        }
        if !crate::fetch::is_allowed_public_url_str(&feed) {
            continue;
        }
        let Ok(resp) = client.get(&feed).send().await else { continue };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(text) = resp.text().await else { continue };
        for link in crawl_policy::parse_feed_links(&text, &feed) {
            let Ok(u) = reqwest::Url::parse(&link) else { continue };
            if host_key(u.host_str().unwrap_or("")) != seed_host {
                continue;
            }
            if crawl_policy::query_trap_reason(&u).is_some()
                || crawl_policy::is_asset_extension(&u)
                || crawl_policy::is_utility_path(&u).is_some()
            {
                continue;
            }
            let Some(canon) = canonicalize_url(&link) else { continue };
            if seen.insert(canon.clone()) {
                out.push(canon);
                if out.len() >= limit {
                    break;
                }
            }
        }
    }
    out
}

/// Classify + score outgoing links for the frontier (pure, unit-testable).
/// Filters utility/trap/asset URLs and junk hosts, caps distinct new external
/// hosts, ranks within each bucket by crawl-policy score, and orders buckets
/// by crawl mode (1 internal-first, 2 equal, 3 discover-new-sites, 4 recrawl).
pub fn order_links_meta(
    links: &[LinkMeta],
    seed_host: &str,
    cfg: &CrawlConfig,
    new_hosts: &mut std::collections::HashSet<String>,
) -> Vec<(f64, LinkMeta)> {
    let external_allowed = !cfg.same_host_only || cfg.mode != 1;
    let seed_host = host_key(seed_host);
    let (mut seed_links, mut known_links, mut ext_home, mut ext_links) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut dedup: std::collections::HashSet<String> = std::collections::HashSet::new();

    for lm in links {
        let Some(canon) = canonicalize_url(&lm.url) else { continue };
        if !dedup.insert(canon.clone()) {
            continue;
        }
        let Ok(u) = reqwest::Url::parse(&canon) else { continue };
        let host = host_key(u.host_str().unwrap_or(""));
        if !is_crawlable_host(&host) {
            continue;
        }
        if cfg.respect_nofollow && lm.rel.to_lowercase().contains("nofollow") {
            continue;
        }
        let Some(score) = crawl_policy::score_link(
            &canon,
            &seed_host,
            &lm.anchor,
            &lm.rel,
            lm.navigational,
        ) else {
            continue;
        };
        let segments = u.path_segments().map(|s| s.count()).unwrap_or(0);
        let is_archive = u.path().starts_with("/topic/")
            || u.path().contains("/author/")
            || u.path().starts_with("/topic");
        let mut lm = lm.clone();
        lm.url = canon;
        if host == seed_host {
            if segments >= 2 && !is_archive {
                seed_links.push((score, lm));
            } else {
                known_links.push((score, lm));
            }
        } else if !external_allowed {
            continue;
        } else if cfg.known_domains.contains(&host) {
            known_links.push((score, lm));
        } else {
            // New external host: enroll homepage first, cap distinct new hosts.
            if new_hosts.insert(host.clone()) && new_hosts.len() > cfg.max_new_sites {
                new_hosts.remove(&host);
                continue;
            }
            if !new_hosts.contains(&host) {
                continue;
            }
            if segments <= 1 {
                ext_home.push((score, lm));
            } else {
                ext_links.push((score, lm));
            }
        }
    }
    let sort_bucket = |v: &mut Vec<(f64, LinkMeta)>| {
        v.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.url.cmp(&b.1.url))
        });
    };
    sort_bucket(&mut seed_links);
    sort_bucket(&mut known_links);
    sort_bucket(&mut ext_home);
    sort_bucket(&mut ext_links);
    let cap = if cfg.max_links_per_page > 0 {
        cfg.max_links_per_page
    } else {
        usize::MAX
    };
    let ordered = match cfg.mode {
        3 => [ext_home, ext_links, seed_links, known_links].concat(), // discover new sites first
        4 => [known_links, seed_links, ext_home, ext_links].concat(), // recrawl known first
        2 => [seed_links, ext_home, known_links, ext_links].concat(), // all equal-ish
        _ => [seed_links, known_links, ext_home, ext_links].concat(), // 1: internal first
    };
    ordered.into_iter().take(cap).collect()
}

/// Backwards-compatible URL-list ordering (used by tests/old callers).
pub fn order_links(
    links: &[String],
    seed_host: &str,
    cfg: &CrawlConfig,
    new_hosts: &mut std::collections::HashSet<String>,
) -> Vec<String> {
    let meta: Vec<LinkMeta> = links
        .iter()
        .map(|u| LinkMeta {
            url: u.clone(),
            anchor: String::new(),
            rel: String::new(),
            title: String::new(),
            navigational: false,
        })
        .collect();
    order_links_meta(&meta, seed_host, cfg, new_hosts)
        .into_iter()
        .map(|(_, l)| l.url)
        .collect()
}

/// Breadth-first site crawl feeding an existing id space.
/// `log` receives one human-readable line per event (CLI/TUI progress).
pub async fn crawl_site<F: FnMut(String)>(
    client: &reqwest::Client,
    seed_url: &str,
    start_id: usize,
    cfg: &CrawlConfig,
    mut log: F,
) -> Result<Vec<Doc>, String> {
    use std::collections::{HashSet, VecDeque};
    let seed = reqwest::Url::parse(seed_url).map_err(|e| e.to_string())?;
    let seed_host = host_key(seed.host_str().unwrap_or(""));
    let origin = format!("{}://{}", seed.scheme(), seed.host_str().unwrap_or(""));
    let rules = robots_rules_for(client, &origin).await;
    let delay_ms = cfg
        .delay_ms
        .max(rules.crawl_delay_ms.unwrap_or(0).min(10_000));

    let mut queue: VecDeque<(String, usize)> = VecDeque::new();
    let mut visited: HashSet<String> = HashSet::new();
    let mut fetched_finals: HashSet<String> = HashSet::new();
    let mut new_hosts: HashSet<String> = HashSet::new();
    let mut docs: Vec<Doc> = Vec::new();
    let seed_key = canonicalize_url(seed_url).unwrap_or_else(|| seed_url.to_string());
    queue.push_back((seed_url.to_string(), 0));
    visited.insert(seed_key);

    let enqueue_urls = |urls: Vec<String>,
                        depth: usize,
                        queue: &mut VecDeque<(String, usize)>,
                        visited: &mut HashSet<String>| {
        for link in urls {
            let key = canonicalize_url(&link).unwrap_or_else(|| link.clone());
            if visited.insert(key) {
                queue.push_back((link, depth));
            }
        }
    };

    // Sitemap-discovered URLs are queued first (after the seed): fresh
    // article pages, which the homepage may not link directly.
    if cfg.use_sitemap {
        let locs = fetch_sitemap_links(client, &seed, &seed_host, 400, cfg.max_sitemaps).await;
        if !locs.is_empty() {
            log(format!("sitemap: {} same-host page URLs", locs.len()));
        }
        enqueue_urls(locs, 1, &mut queue, &mut visited);
    }

    while let Some((url, depth)) = queue.pop_front() {
        if docs.len() >= cfg.max_pages {
            log(format!("page budget reached ({})", cfg.max_pages));
            break;
        }
        let id = start_id + docs.len();
        match crawl_one(client, &url, id).await {
            Ok(fetched) => {
                let doc = fetched.doc;
                let links_meta = fetched.links_meta;
                let _ = (fetched.canonical, fetched.response_url);
                // Already-indexed page: expand its outbound links (discovery)
                // without re-indexing or spending page budget.
                if cfg.known_urls.contains(&doc.url) {
                    log(format!("known (expanding only): {}", doc.url));
                    if depth < cfg.max_depth {
                        let ordered = order_links_meta(&links_meta, &seed_host, cfg, &mut new_hosts);
                        enqueue_urls(
                            ordered.into_iter().map(|(_, l)| l.url).collect(),
                            depth + 1,
                            &mut queue,
                            &mut visited,
                        );
                    }
                    if delay_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                    }
                    continue;
                }
                // Redirect aliases (www -> apex etc.) / canonical aliases:
                // never index the same final URL twice.
                if !fetched_finals.insert(doc.url.clone()) {
                    log(format!("skip duplicate final URL {}", doc.url));
                    if delay_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                    }
                    continue;
                }
                // Near-duplicate content suppression (session/print variants).
                if docs.iter().any(|d| crawl_policy::is_near_duplicate(&d.body, &doc.body)) {
                    log(format!("skip near-duplicate content {}", doc.url));
                    if delay_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                    }
                    continue;
                }
                if cfg.use_feeds && depth == 0 && !fetched.feeds.is_empty() {
                    let feed_urls = fetch_feed_links(
                        client,
                        &seed,
                        &seed_host,
                        &fetched.feeds,
                        60,
                    )
                    .await;
                    if !feed_urls.is_empty() {
                        log(format!("feeds: {} same-host article URLs", feed_urls.len()));
                    }
                    enqueue_urls(feed_urls, 1, &mut queue, &mut visited);
                }
                log(format!(
                    "[{}/{}] d{depth} {} — {}",
                    docs.len() + 1,
                    cfg.max_pages,
                    doc.title.chars().take(60).collect::<String>(),
                    doc.url
                ));
                docs.push(doc);
                if depth < cfg.max_depth {
                    let ordered = order_links_meta(&links_meta, &seed_host, cfg, &mut new_hosts);
                    enqueue_urls(
                        ordered.into_iter().map(|(_, l)| l.url).collect(),
                        depth + 1,
                        &mut queue,
                        &mut visited,
                    );
                }
            }
            Err(e) => log(format!("skip {url}: {e}")),
        }
        if delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        }
    }
    Ok(docs)
}

/// Priority-heap frontier item for the deep site indexer. Higher score first,
/// tie-break deterministic URL order.
#[derive(Eq, PartialEq)]
struct PriorityUrl {
    score: i64,
    url: String,
    depth: usize,
}
impl Ord for PriorityUrl {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.score
            .cmp(&other.score)
            .then_with(|| other.url.cmp(&self.url))
    }
}
impl PartialOrd for PriorityUrl {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Deep site indexer (also called by `begard index-site`): priority-ordered
/// crawl seeded by homepage + full recursive sitemap + RSS/Atom feeds +
/// section hubs + pagination links, with near-duplicate suppression and
/// optional per-section page caps. Unlike `crawl_site`, sitemap and feed
/// links compete by score in one heap so the budget goes to articles first.
pub async fn crawl_site_deep<F: FnMut(String)>(
    client: &reqwest::Client,
    seed_url: &str,
    start_id: usize,
    cfg: &CrawlConfig,
    mut log: F,
) -> Result<Vec<Doc>, String> {
    use std::collections::{BinaryHeap, HashMap, HashSet};
    let seed = reqwest::Url::parse(seed_url).map_err(|e| e.to_string())?;
    let seed_host = host_key(seed.host_str().unwrap_or(""));
    let origin = format!("{}://{}", seed.scheme(), seed.host_str().unwrap_or(""));
    let rules = robots_rules_for(client, &origin).await;
    let delay_ms = cfg
        .delay_ms
        .max(rules.crawl_delay_ms.unwrap_or(0).min(10_000));

    let mut heap: BinaryHeap<PriorityUrl> = BinaryHeap::new();
    let mut visited: HashSet<String> = HashSet::new();
    let mut fetched_finals: HashSet<String> = HashSet::new();
    let mut docs: Vec<Doc> = Vec::new();
    let mut sections: HashMap<String, usize> = HashMap::new();
    let mut new_hosts: HashSet<String> = HashSet::new();
    let mut duplicates = 0usize;

    let seed_key = canonicalize_url(seed_url).unwrap_or_else(|| seed_url.to_string());
    visited.insert(seed_key);
    heap.push(PriorityUrl { score: i64::MAX / 2, url: seed_url.to_string(), depth: 0 });

    if cfg.use_sitemap {
        let locs = fetch_sitemap_links(client, &seed, &seed_host, 800, cfg.max_sitemaps.max(8)).await;
        let mut added = 0usize;
        for loc in locs {
            let key = canonicalize_url(&loc).unwrap_or_else(|| loc.clone());
            if !visited.insert(key) {
                continue;
            }
            let score = crawl_policy::score_link(&loc, &seed_host, "", "", false).unwrap_or(1.0);
            heap.push(PriorityUrl {
                score: (score * 1000.0) as i64,
                url: loc,
                depth: 1,
            });
            added += 1;
        }
        if added > 0 {
            log(format!("sitemap: {added} ranked URLs queued"));
        }
    }

    while let Some(item) = heap.pop() {
        if docs.len() >= cfg.max_pages {
            log(format!("page budget reached ({})", cfg.max_pages));
            break;
        }
        let url = item.url;
        let depth = item.depth;
        let section = reqwest::Url::parse(&url)
            .ok()
            .and_then(|u| u.path_segments().and_then(|mut s| s.next()).map(|x| x.to_string()))
            .unwrap_or_default();
        if depth > 0 && cfg.max_pages_per_section > 0 && !section.is_empty() {
            let count = sections.entry(section.clone()).or_insert(0);
            if *count >= cfg.max_pages_per_section {
                log(format!("section budget reached (/{section}) — skip {url}"));
                continue;
            }
        }
        let id = start_id + docs.len();
        match crawl_one(client, &url, id).await {
            Ok(fetched) => {
                let doc = fetched.doc;
                let links_meta = fetched.links_meta;
                if cfg.known_urls.contains(&doc.url) {
                    log(format!("known (expanding only): {}", doc.url));
                    if depth < cfg.max_depth {
                        let ordered = order_links_meta(&links_meta, &seed_host, cfg, &mut new_hosts);
                        for (score, lm) in ordered {
                            let key = canonicalize_url(&lm.url).unwrap_or_else(|| lm.url.clone());
                            if visited.insert(key) {
                                heap.push(PriorityUrl {
                                    score: (score * 1000.0) as i64,
                                    url: lm.url,
                                    depth: depth + 1,
                                });
                            }
                        }
                    }
                    if delay_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                    }
                    continue;
                }
                if !fetched_finals.insert(doc.url.clone()) {
                    log(format!("skip duplicate final URL {}", doc.url));
                    if delay_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                    }
                    continue;
                }
                if docs.iter().any(|d| crawl_policy::is_near_duplicate(&d.body, &doc.body)) {
                    duplicates += 1;
                    log(format!("skip near-duplicate content {}", doc.url));
                    if delay_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                    }
                    continue;
                }
                if !section.is_empty() {
                    *sections.entry(section.clone()).or_insert(0) += 1;
                }
                if depth == 0 && cfg.use_feeds {
                    let feed_urls = fetch_feed_links(client, &seed, &seed_host, &fetched.feeds, 100).await;
                    for link in feed_urls {
                        let key = canonicalize_url(&link).unwrap_or_else(|| link.clone());
                        if visited.insert(key) {
                            let score = crawl_policy::score_link(&link, &seed_host, "feed", "", false)
                                .unwrap_or(8.0);
                            heap.push(PriorityUrl {
                                score: (score * 1000.0) as i64,
                                url: link,
                                depth: 1,
                            });
                        }
                    }
                }
                log(format!(
                    "[{}/{}] d{depth} {} — {}",
                    docs.len() + 1,
                    cfg.max_pages,
                    doc.title.chars().take(60).collect::<String>(),
                    doc.url
                ));
                docs.push(doc);
                if depth < cfg.max_depth {
                    let ordered = order_links_meta(&links_meta, &seed_host, cfg, &mut new_hosts);
                    for (score, lm) in ordered {
                        let key = canonicalize_url(&lm.url).unwrap_or_else(|| lm.url.clone());
                        if visited.insert(key) {
                            heap.push(PriorityUrl {
                                score: (score * 1000.0) as i64,
                                url: lm.url,
                                depth: depth + 1,
                            });
                        }
                    }
                }
            }
            Err(e) => log(format!("skip {url}: {e}")),
        }
        if delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        }
    }
    if duplicates > 0 {
        log(format!("near-duplicate pages skipped: {duplicates}"));
    }
    Ok(docs)
}

/// Canonicalize a URL for frontier dedup / light crawling:
/// lowercase host without `www.`, no fragment, no tracking query params
/// (`utm_*`, `fbclid`, `gclid`, `ref`, …), no trailing slash except root.
/// Returns `None` for non-HTTP(S) or uncrawlable hosts.
pub fn canonicalize_url(raw: &str) -> Option<String> {
    let clean = crawl_policy::clean_url(raw, true)?;
    let u = reqwest::Url::parse(&clean).ok()?;
    let host = host_key(u.host_str()?);
    if !is_crawlable_host(&host) {
        return None;
    }
    Some(clean)
}

/// Role of a crawler worker in the parallel pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CrawlRole {
    /// Discover and fetch new external sites (external outlinks).
    NewSite,
    /// Fetch top-level main sections such as `/main`, `/news`, `/blog`.
    MainSection,
    /// Follow miscellaneous and paginated news subpages (`/news/page2`, articles).
    MiscPage,
}

impl CrawlRole {
    pub fn key(self) -> &'static str {
        match self {
            CrawlRole::NewSite => "new_site",
            CrawlRole::MainSection => "main_section",
            CrawlRole::MiscPage => "misc_page",
        }
    }
}

/// True for a top-level section hub path: `/main`, `/news`, `/blog`,
/// `/اخبار`, `/وبلاگ` (with or without trailing slash/subpath).
pub fn is_main_section_path(path: &str) -> bool {
    let p = path.trim().to_lowercase();
    let first = p
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or("");
    matches!(first, "main" | "news" | "blog" | "اخبار" | "وبلاگ" | "articles" | "mag")
        && p.trim_start_matches('/').split('/').nth(1).map_or(true, |seg| seg.is_empty() || seg != "page")
}

/// True for pagination-style news/misc subpages: `/news/page2`,
/// `/news/page/2`, `/blog/page-3`, `/اخبار/صفحه/2`.
pub fn is_pagination_path(path: &str) -> bool {
    let p = path.to_lowercase();
    if p.contains("/page/") || p.contains("/page-") || p.contains("/صفحه/") {
        return true;
    }
    p.split('/').any(|seg| {
        seg.strip_prefix("page")
            .map(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or(false)
    })
}

/// Extract demand search terms from recent under-served queries. Tokens
/// are normalized with the shared index tokenizer, stopwords/single-char/
/// numeric tokens dropped, and Persian terms also get a Latin transliteration
/// alias so they can match domain names and URL paths. Deterministic and
/// bounded (`max_terms`).
pub fn gap_terms(queries: &[String], max_terms: usize) -> Vec<String> {
    use crate::query_intel;
    use crate::tokenizer::{is_stopword, tokenize};
    let mut out: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for q in queries {
        for tok in tokenize(q) {
            if tok.chars().count() < 2
                || is_stopword(&tok)
                || tok.chars().all(|c| c.is_ascii_digit())
            {
                continue;
            }
            if seen.insert(tok.clone()) {
                out.push(tok.clone());
            }
            let persian = tok.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
            if persian {
                let tr: String = query_intel::transliterate_fa(&tok)
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .collect::<String>()
                    .to_lowercase();
                if tr.len() >= 3 && seen.insert(tr.clone()) {
                    out.push(tr);
                }
            }
            if out.len() >= max_terms {
                return out;
            }
        }
    }
    out
}

/// Decode `%XX` escapes in a URL path so Persian/Unicode path segments can
/// be matched against gap terms (lossy, allocation-light).
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| -> Option<u8> {
                match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Demand boost for a frontier URL: how many under-served search terms
/// appear in its domain or decoded path. Used to prioritize crawling pages
/// the index is actually missing (Mwmbl-style seed crawl for coverage gaps).
pub fn demand_boost(url: &str, gap_terms: &[String]) -> f64 {
    if gap_terms.is_empty() {
        return 0.0;
    }
    let lower_url = url.to_lowercase();
    let decoded = percent_decode(&lower_url);
    let mut hits = 0usize;
    for t in gap_terms {
        let tl = t.to_lowercase();
        if tl.chars().count() < 2 {
            continue;
        }
        if decoded.contains(&tl) {
            hits += 1;
        }
    }
    (hits.min(4) as f64) * 18.0
}

/// Seed-domain productivity boost for frontier ordering (Mwmbl
/// seed-domain new-page score): EWMA new-pages/fetch mapped to 0..20.
pub fn productivity_boost(productivity: f64) -> f64 {
    productivity.clamp(0.0, 1.0) * 20.0
}

/// Whether a stale domain should be skipped for seed selection: domains that
/// yielded no new pages for several consecutive fetches are dropped unless a
/// recent demand-gap query explicitly wants them (Mwmbl stale-page drop).
pub fn skip_stale_seed(
    domain: &str,
    stale: &std::collections::HashSet<String>,
    demand_boost: f64,
) -> bool {
    demand_boost <= 0.0 && stale.contains(&domain.trim_start_matches("www.").to_lowercase())
}

/// Interleave frontier candidates round-robin across domains with a
/// per-domain cap, so one large site can't monopolize a seed batch
/// (adapted from Mwmbl seed-crawl rounds: one URL per domain per round,
/// bounded pages per domain). Input order is preserved as the priority
/// order within each domain.
pub fn round_robin_by_domain(
    items: Vec<(String, String, f64)>,
    max_per_domain: usize,
    limit: usize,
) -> Vec<(String, String, f64)> {
    if items.is_empty() || limit == 0 || max_per_domain == 0 {
        return Vec::new();
    }
    let mut order: Vec<String> = Vec::new();
    let mut buckets: HashMap<String, std::collections::VecDeque<(String, String, f64)>> =
        HashMap::new();
    for it in items {
        let key = it.1.to_lowercase();
        if !buckets.contains_key(&key) {
            order.push(key.clone());
        }
        buckets.entry(key).or_default().push_back(it);
    }
    let mut taken: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    while out.len() < limit {
        let mut progressed = false;
        for key in &order {
            if out.len() >= limit {
                break;
            }
            let used = taken.get(key).copied().unwrap_or(0);
            if used >= max_per_domain {
                continue;
            }
            if let Some(item) = buckets.get_mut(key).and_then(|q| q.pop_front()) {
                out.push(item);
                taken.insert(key.clone(), used + 1);
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    out
}

/// Classify a queue item into a worker role.
pub fn classify_role(url: &str, source: &str) -> CrawlRole {
    let path = reqwest::Url::parse(url)
        .map(|u| u.path().to_string())
        .unwrap_or_default();
    let p = path.trim();
    if source == "outlink" || p.is_empty() || p == "/" {
        return CrawlRole::NewSite;
    }
    if is_pagination_path(p) {
        return CrawlRole::MiscPage;
    }
    if is_main_section_path(p) {
        return CrawlRole::MainSection;
    }
    CrawlRole::MiscPage
}

/// Build the ordered worker role plan from the configured role counts. The
/// returned vector always has exactly `workers` entries; missing roles are
/// filled round-robin (main-section first, then new-site, then misc) and
/// extra roles are trimmed in reverse.
pub fn role_plan(workers: usize, new_site: usize, main_section: usize, misc_page: usize) -> Vec<CrawlRole> {
    let workers = workers.max(1);
    let mut plan = Vec::with_capacity(workers);
    let counts = [
        (CrawlRole::NewSite, new_site),
        (CrawlRole::MainSection, main_section),
        (CrawlRole::MiscPage, misc_page),
    ];
    for (role, count) in counts {
        for _ in 0..count.min(workers) {
            if plan.len() < workers {
                plan.push(role);
            }
        }
    }
    let fill = [CrawlRole::MainSection, CrawlRole::NewSite, CrawlRole::MiscPage];
    let mut i = 0;
    while plan.len() < workers {
        plan.push(fill[i % fill.len()]);
        i += 1;
    }
    plan
}

/// Assign claims to worker roles honoring the per-role quotas of `plan`.
/// Surplus claims after every role's quota is filled still get a role (so no
/// claimed URL is dropped), grouped starting from the lightest-loaded role.
pub fn assign_role_batch(
    items: Vec<crate::store::QueueItem>,
    plan: &[CrawlRole],
) -> Vec<(crate::store::QueueItem, CrawlRole)> {
    let mut quota: HashMap<CrawlRole, usize> = HashMap::new();
    for r in plan {
        *quota.entry(*r).or_insert(0) += 1;
    }
    let total_slots = plan.len().max(1);
    let mut out: Vec<(crate::store::QueueItem, CrawlRole)> = Vec::new();
    let mut leftovers: Vec<(crate::store::QueueItem, CrawlRole)> = Vec::new();
    for item in items {
        let role = classify_role(&item.url, &item.source);
        let left = quota.entry(role).or_insert(0);
        if *left > 0 && out.len() < total_slots {
            *left -= 1;
            out.push((item, role));
        } else {
            leftovers.push((item, role));
        }
    }
    for (item, mut role) in leftovers {
        if out.len() >= total_slots {
            break;
        }
        // Prefer a role that still has quota, if any.
        if let Some((r, _)) = quota.iter().find(|(_, v)| **v > 0) {
            role = *r;
            if let Some(v) = quota.get_mut(&role) {
                *v -= 1;
            }
        }
        out.push((item, role));
    }
    out
}

/// Light internal-link miner: same-host URLs found in indexed pages' outlinks
/// that are not indexed yet. Ranked by how many indexed pages link to them
/// (article/list pages linked from many pages first). This is what turns the
/// light crawler from a homepage-only crawler into a continuous deep-page
/// crawler without refetching known pages.
pub fn internal_page_candidates(docs: &[Doc], limit: usize) -> Vec<(String, String, f64)> {
    use std::collections::HashMap;
    let known: std::collections::HashSet<String> = docs
        .iter()
        .filter_map(|d| canonicalize_url(&d.url))
        .collect();
    let mut counts: HashMap<String, (String, usize)> = HashMap::new();
    for doc in docs {
        let host = host_key(&doc.domain);
        for link in &doc.outlinks {
            let Some(canon) = canonicalize_url(link) else { continue };
            let Ok(u) = reqwest::Url::parse(&canon) else { continue };
            if host_key(u.host_str().unwrap_or("")) != host {
                continue;
            }
            let path = u.path().to_lowercase();
            if path == "/" || known.contains(&canon) {
                continue;
            }
            let junk = path.contains("/tag/")
                || path.contains("/category/")
                || path.contains("/author/")
                || path.contains("/search")
                || path.contains("/feed")
                || (path.contains("/page/") && !is_pagination_path(&path))
                || path.contains("/wp-")
                || path.contains("/login")
                || path.contains("/cart")
                || path.contains("/checkout")
                || path.contains("/account")
                || path.contains("/replytocom")
                || path.contains("/amp")
                || [
                    ".jpg", ".jpeg", ".png", ".gif", ".webp", ".svg", ".css", ".js",
                    ".zip", ".rar", ".mp4", ".mp3", ".pdf", ".xml", ".json",
                ]
                .iter()
                .any(|ext| path.ends_with(ext));
            if junk
                || u.query().is_some()
                || crawl_policy::is_utility_path(&u).is_some()
                || crawl_policy::path_trap_reason(&u).is_some()
                || crawl_policy::query_trap_reason(&u).is_some()
                || crawl_policy::is_asset_extension(&u)
            {
                continue;
            }
            let e = counts.entry(canon).or_insert_with(|| (host.clone(), 0));
            e.1 += 1;
        }
    }
    // A page linked from only one page can still be valuable (article), but
    // pages linked repeatedly across the site (section/hub pages) go first.
    let mut out: Vec<(String, String, f64)> = counts
        .into_iter()
        .map(|(url, (dom, c))| {
            let mut score = 60.0 + (c as f64) * 8.0;
            if let Ok(u) = reqwest::Url::parse(&url) {
                if crawl_policy::is_article_like(&u) {
                    score += 10.0;
                } else if crawl_policy::is_section_hub(&u) {
                    score += 4.0;
                }
                if u.path().contains("/page/") {
                    score -= 25.0;
                }
            }
            (url, dom, score)
        })
        .collect();
    out.sort_by(|a, b| {
        b.2.partial_cmp(&a.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    out.truncate(limit);
    out
}

/// Non-.ir hosts that are major Persian-web properties and worth treating as
/// Persian-web frontier candidates when linked from an indexed page.
const PERSIAN_GLOBAL_HOSTS: &[&str] = &[
    "aparat.com", "digikala.com", "zarinpal.com", "torob.com", "sheypoor.com",
    "filimo.com", "virgool.io", "balad.ir", "snapp.ir", "tapsell.ir",
    "alibaba.ir", "namava.ir", "bazaar.ir", "shad.ir", "eitaa.com",
    "rubika.ir", "splus.ir", "mihanstore.net", "khanoumi.com", "basalam.com",
];

/// Whether an external host belongs to the Persian web expansion target:
/// any `.ir` host, or a curated major Persian site on a global TLD. Foreign
/// widgets/social/CDN hosts (mailchimp, zapier, twitter, …) are rejected so
/// page-by-page recursion stays focused on Persian sites.
pub fn is_persian_external_host(host: &str) -> bool {
    let h = host_key(host);
    h.ends_with(".ir")
        || h == "ir"
        || PERSIAN_GLOBAL_HOSTS
            .iter()
            .any(|p| h == *p || h.ends_with(&format!(".{p}")))
}

/// Immediate page-by-page + new-site discovery from a freshly fetched page.
///
/// Returns `(internal_pages, external_homepages)` where:
/// * `internal_pages` are same-host, not-yet-indexed URLs (articles, sections,
///   pagination) filtered with the same junk/utility/asset rules as the deep
///   page miner — each is queued so the crawler recursively walks every page
///   of every discovered Persian site;
/// * `external_homepages` are new external hosts whose homepage should be
///   fetched next. Bounded per page to keep the frontier diverse and memory
///   small.
pub fn discover_frontier_links(
    doc: &Doc,
    known_urls: &std::collections::HashSet<String>,
    known_domains: &std::collections::HashSet<String>,
    current_url: &str,
    max_internal: usize,
    max_external: usize,
) -> (Vec<(String, String)>, Vec<(String, String)>) {
    use std::collections::HashSet;
    let host = host_key(&doc.domain);
    let current_canon = canonicalize_url(current_url);
    let mut seen_internal: HashSet<String> = HashSet::new();
    let mut internal: Vec<(String, String)> = Vec::new();
    let mut seen_hosts: HashSet<String> = HashSet::new();
    let mut external: Vec<(String, String)> = Vec::new();

    for link in &doc.outlinks {
        let Some(canon) = canonicalize_url(link) else { continue };
        let Ok(u) = reqwest::Url::parse(&canon) else { continue };
        let link_host = host_key(u.host_str().unwrap_or(""));
        if !is_crawlable_host(&link_host) {
            continue;
        }
        if link_host == host {
            if internal.len() >= max_internal
                || known_urls.contains(&canon)
                || current_canon.as_deref() == Some(canon.as_str())
            {
                continue;
            }
            let path = u.path().to_lowercase();
            let junk = path == "/"
                || path.is_empty()
                || path.contains("/tag/")
                || path.contains("/category/")
                || path.contains("/author/")
                || path.contains("/search")
                || path.contains("/feed")
                || (path.contains("/page/") && !is_pagination_path(&path))
                || path.contains("/wp-")
                || path.contains("/login")
                || path.contains("/cart")
                || path.contains("/checkout")
                || path.contains("/account")
                || path.contains("/replytocom")
                || path.contains("/amp")
                || [".jpg", ".jpeg", ".png", ".gif", ".webp", ".svg", ".css", ".js",
                    ".zip", ".rar", ".mp4", ".mp3", ".pdf", ".xml", ".json"]
                    .iter()
                    .any(|ext| path.ends_with(ext));
            if junk
                || u.query().is_some()
                || crawl_policy::is_utility_path(&u).is_some()
                || crawl_policy::path_trap_reason(&u).is_some()
                || crawl_policy::query_trap_reason(&u).is_some()
                || crawl_policy::is_asset_extension(&u)
            {
                continue;
            }
            if seen_internal.insert(canon.clone()) {
                internal.push((canon, doc.domain.clone()));
            }
        } else {
            if external.len() >= max_external
                || known_domains.contains(&link_host)
                || !is_persian_external_host(&link_host)
                || !seen_hosts.insert(link_host.clone())
            {
                continue;
            }
            // Prefer https for new external homepage candidates.
            external.push((format!("https://{link_host}/"), link_host));
        }
    }
    (internal, external)
}

/// External-host candidates from indexed pages' outlinks.
/// Returns (host, pages_linking, total_links, homepage_url) sorted by
/// pages_linking desc — sites many indexed pages point to rank first.
pub fn candidate_hosts(docs: &[Doc]) -> Vec<(String, usize, usize, String)> {
    use std::collections::HashMap;
    let known: std::collections::HashSet<String> =
        docs.iter().map(|d| host_key(&d.domain)).collect();
    let mut by_host: HashMap<String, (usize, usize, String)> = HashMap::new();
    for doc in docs {
        let mut hosts_on_page: std::collections::HashSet<String> = std::collections::HashSet::new();
        for link in &doc.outlinks {
            let Ok(u) = reqwest::Url::parse(link) else { continue };
            if u.query().is_some()
                || u.path().contains("/tag/")
                || u.path().contains("/category/")
                || crawl_policy::is_utility_path(&u).is_some()
                || crawl_policy::is_asset_extension(&u)
                || crawl_policy::path_trap_reason(&u).is_some()
                || crawl_policy::query_trap_reason(&u).is_some()
            {
                continue;
            }
            let host = host_key(u.host_str().unwrap_or(""));
            if !is_crawlable_host(&host) || known.contains(&host) {
                continue;
            }
            let e = by_host
                .entry(host.clone())
                .or_insert_with(|| (0, 0, format!("{}://{}/", u.scheme(), host)));
            e.1 += 1;
            hosts_on_page.insert(host);
        }
        for h in hosts_on_page {
            if let Some(e) = by_host.get_mut(&h) {
                e.0 += 1;
            }
        }
    }
    let mut v: Vec<(String, usize, usize, String)> =
        by_host.into_iter().map(|(h, (p, t, home))| (h, p, t, home)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)).then_with(|| a.0.cmp(&b.0)));
    v
}

pub struct DiscoverConfig {
    pub max_new_sites: usize,
    pub max_pages_per_site: usize,
    pub depth: usize,
    pub delay_ms: u64,
    /// Cap on indexed pages to (re)fetch for link backfill; 0 = all.
    pub max_fetch: usize,
}

impl Default for DiscoverConfig {
    fn default() -> Self {
        DiscoverConfig { max_new_sites: 10, max_pages_per_site: 3, depth: 1, delay_ms: 500, max_fetch: 0 }
    }
}

/// Find NEW sites from the outbound links of already-indexed pages:
/// 1) backfill missing outlinks by refetching indexed pages (robots-respecting),
/// 2) rank external hosts by how many indexed pages link to them,
/// 3) crawl the top hosts' homepages (bounded), returning their docs.
/// The caller owns `docs` (backfilled outlinks are mutated in place; the
/// caller extends its corpus with the returned docs and persists both).
pub async fn discover_new_sites<F: FnMut(String)>(
    client: &reqwest::Client,
    docs: &mut Vec<Doc>,
    cfg: &DiscoverConfig,
    mut log: F,
) -> Result<Vec<Doc>, String> {
    // Phase 1: ensure every indexed page contributes its outlinks.
    let total = docs.len();
    let mut fetched = 0usize;
    for i in 0..total {
        if cfg.max_fetch > 0 && fetched >= cfg.max_fetch {
            log(format!("link fetch budget reached ({})", cfg.max_fetch));
            break;
        }
        if !docs[i].outlinks.is_empty() {
            continue;
        }
        let url = docs[i].url.clone();
        let id = docs[i].id;
        match crawl_one(client, &url, id).await {
            Ok(fetched_page) => {
                docs[i].outlinks = fetched_page.links;
                fetched += 1;
                if (i + 1) % 20 == 0 {
                    log(format!("backfilled outlinks {}/{total} pages…", i + 1));
                }
            }
            Err(e) => log(format!("link fetch failed {url}: {e}")),
        }
        if cfg.delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(cfg.delay_ms)).await;
        }
    }

    // Phase 2: rank new external hosts by inbound link popularity.
    let candidates = candidate_hosts(docs);
    log(format!(
        "{} new-site candidates from indexed links; top: {}",
        candidates.len(),
        candidates
            .iter()
            .take(5)
            .map(|(h, p, _, _)| format!("{h}({p})"))
            .collect::<Vec<_>>()
            .join(", ")
    ));

    // Phase 3: crawl the winners' homepages.
    let mut new_docs: Vec<Doc> = Vec::new();
    let known_domains: std::collections::HashSet<String> =
        docs.iter().map(|d| host_key(&d.domain)).collect();
    for (host, pages_linking, total_links, homepage) in
        candidates.into_iter().take(cfg.max_new_sites)
    {
        log(format!(
            "founding new site {host} (linked from {pages_linking} indexed pages, {total_links} links) -> {homepage}"
        ));
        let site_cfg = CrawlConfig {
            max_pages: cfg.max_pages_per_site,
            max_depth: cfg.depth,
            same_host_only: true,
            delay_ms: cfg.delay_ms,
            known_domains: known_domains.clone(),
            known_urls: docs.iter().map(|d| d.url.clone()).collect(),
            ..Default::default()
        };
        let start_id = docs
            .iter()
            .chain(new_docs.iter())
            .map(|d| d.id + 1)
            .max()
            .unwrap_or(0);
        match crawl_site(client, &homepage, start_id, &site_cfg, |line| log(line)).await {
            Ok(mut got) => {
                log(format!("  {host}: indexed {} pages", got.len()));
                new_docs.append(&mut got);
            }
            Err(e) => log(format!("  {host}: failed: {e}")),
        }
    }
    Ok(new_docs)
}

pub fn http_client() -> reqwest::Client {
    // Tuned for 500 simultaneous cross-site requests: short connect timeout,
    // one idle pooled socket per host, TCP_NODELAY, and no unbounded pool.
    // The shared SSRF guard (private-IP DNS filter + safe redirect policy) is
    // always enabled. Invalid TLS certificates are rejected by default; some
    // small Persian sites use broken certs, so operators can opt in with
    // BEGARD_CRAWLER_ALLOW_INVALID_CERTS=1 (never send credentials while set).
    let insecure_tls = std::env::var("BEGARD_CRAWLER_ALLOW_INVALID_CERTS")
        .map(|v| {
            let t = v.trim().to_ascii_lowercase();
            t == "1" || t == "true" || t == "yes" || t == "on"
        })
        .unwrap_or(false);
    let mut builder = crate::fetch::secure_client_builder()
        .timeout(std::time::Duration::from_secs(15))
        .connect_timeout(std::time::Duration::from_secs(6))
        .pool_max_idle_per_host(1)
        .pool_idle_timeout(std::time::Duration::from_secs(30))
        .tcp_nodelay(true)
        .redirect(crate::fetch::safe_redirect_policy(10))
        .user_agent("BegardBot/2.0");
    if insecure_tls {
        builder = builder
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true);
    }
    builder.build().expect("client")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_fields_and_links() {
        let html = r#"<html><head><title>Test Page</title>
            <meta name="description" content="A test page"></head>
            <body><script>evil()</script><h1>Hello</h1><p>World body text</p>
            <a href="/next">next</a><a href="https://other.example/x">x</a></body></html>"#;
        let ex = extract(html, "https://example.org/a");
        assert_eq!(ex.title, "Test Page");
        assert_eq!(ex.meta_desc, "A test page");
        assert!(ex.headings.contains("Hello"));
        assert!(ex.body.contains("World body text"), "{}", ex.body);
        assert!(!ex.body.contains("evil"));
        assert!(ex.links.contains(&"https://example.org/next".to_string()));
        assert!(ex.links.contains(&"https://other.example/x".to_string()));
    }

    #[test]
    fn extract_news_meta() {
        let html = r#"<html><head><title></title>
            <meta property="og:title" content="خبر فوری">
            <meta property="article:published_time" content="2026-12-20T10:00:00+03:30">
            </head><body><p>متن خبر درباره فناوری</p></body></html>"#;
        let ex = extract(html, "https://www.digiato.com/news/1");
        assert_eq!(ex.title, "خبر فوری"); // og fallback
        assert_eq!(ex.published_at, "2026-12-20T10:00:00+03:30");
        assert_eq!(detect_lang(&ex.body), "fa");
    }

    #[test]
    fn order_links_modes_like_start_py() {
        let links: Vec<String> = [
            "https://digiato.com/news/story-one",
            "https://digiato.com/",
            "https://example.com/",
            "https://newblog.example/post/1",
            "https://twitter.com/someone/status/1",
            "https://digiato.com/?s=search",
            "https://known.example.org/article",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();

        // Mode 1 (default, same-host only): internal only, articles first.
        let cfg = CrawlConfig::default();
        let mut seen = std::collections::HashSet::new();
        let out = order_links(&links, "digiato.com", &cfg, &mut seen);
        assert_eq!(out, vec!["https://digiato.com/news/story-one", "https://digiato.com/"]);

        // Mode 3 (discover new sites): external homepages first; junk + utility filtered; cap enforced.
        let cfg = CrawlConfig { mode: 3, same_host_only: false, max_new_sites: 1, ..Default::default() };
        let mut seen = std::collections::HashSet::new();
        let out = order_links(&links, "digiato.com", &cfg, &mut seen);
        assert_eq!(out.first().map(|s| s.as_str()), Some("https://example.com/"), "{out:?}");
        assert!(!out.iter().any(|l| l.contains("twitter")), "{out:?}");
        assert!(!out.iter().any(|l| l.contains("?s=")), "{out:?}");
        // max_new_sites=1: newblog.example must be excluded (example.com took the slot).
        assert!(!out.iter().any(|l| l.contains("newblog")), "{out:?}");
        // Internal article still present, after externals.
        assert!(out.iter().any(|l| l.contains("story-one")), "{out:?}");
    }

    #[test]
    fn candidate_hosts_ranking_and_filters() {
        let mk = |id: usize, domain: &str, outlinks: Vec<&str>| Doc {
            id,
            url: format!("https://{domain}/p{id}"),
            domain: domain.to_string(),
            title: "t".to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: String::new(),
            lang: String::new(),
            published_at: String::new(),
            outlinks: outlinks.iter().map(|s| s.to_string()).collect(),
            unsafe_flag: false,
        };
        let docs = vec![
            mk(0, "digiato.com", vec!["https://github.com/org/repo", "https://example.com/a", "https://twitter.com/x"]),
            mk(1, "digiato.com", vec!["https://github.com/org/other", "https://digiato.com/internal"]),
            mk(2, "tabnak.ir", vec!["https://github.com/org", "https://newblog.example/x?y=1", "http://nodot/"]),
            mk(3, "tabnak.ir", vec!["http://192.168.208.31/", "http://127.0.0.1/x", "https://github.com/org/third"]),
        ];
        let cands = candidate_hosts(&docs);
        // github.com linked from 4 indexed pages ranks first; known/junk/IP/
        // query/dotless filtered.
        assert_eq!(cands[0].0, "github.com");
        assert_eq!(cands[0].1, 4);
        assert_eq!(cands[0].3, "https://github.com/");
        assert!(
            cands.iter().all(|(h, _, _, _)| !matches!(h.as_str(), "digiato.com" | "twitter.com" | "newblog.example" | "nodot" | "192.168.208.31" | "127.0.0.1")),
            "{cands:?}"
        );
        assert!(cands.iter().any(|(h, _, _, _)| h == "example.com"));
    }

    #[test]
    fn host_filter_and_sitemap_parse() {
        assert!(!is_crawlable_host("192.168.208.31"));
        assert!(!is_crawlable_host("127.0.0.1"));
        assert!(!is_crawlable_host("localhost"));
        assert!(!is_crawlable_host("twitter.com"));
        assert!(!is_crawlable_host("nodot"));
        assert!(!is_crawlable_host("printer.local"));
        assert!(!is_crawlable_host("ir.linkedin.com"));
        assert!(!is_crawlable_host("maps.app.goo.gl"));
        assert!(is_crawlable_host("digiato.com"));
        assert!(is_crawlable_host("sub.example.org"));

        let xml = r#"<?xml version="1.0"?><urlset>
            <url><loc>https://example.com/a?x=1&amp;y=2</loc></url>
            <url><loc>https://example.com/news/story</loc></url>
        </urlset>"#;
        assert_eq!(
            parse_sitemap_locs(xml),
            vec!["https://example.com/a?x=1&y=2", "https://example.com/news/story"]
        );
    }

    #[test]
    fn robots_disallow() {
        let r = "User-agent: *\nDisallow: /private/\n";
        assert!(!robots_allows(r, "/private/secret"));
        assert!(robots_allows(r, "/public/page"));
    }

    #[test]
    fn robots_wildcard_blocks_search_pages() {
        // Digiato's real rule: Disallow: *?s=
        let r = "User-agent: *\nDisallow: *?s=\nDisallow: /wp-admin/\n";
        assert!(!robots_allows(r, "/?s=%D8%A7%DB%8C%D9%81%D9%88%D9%86"));
        assert!(!robots_allows(r, "/wp-admin/options.php"));
        assert!(robots_allows(r, "/news/story-123"));
        assert!(robots_match("*?s=", "/?s=x"));
        assert!(!robots_match("*?s=", "/news/tech"));
    }

    #[test]
    fn url_canonicalization_and_internal_page_mining() {
        assert_eq!(
            canonicalize_url("HTTPS://WWW.Example.com:443/news/story/?utm_source=x&id=7#top").as_deref(),
            Some("https://example.com/news/story?id=7")
        );
        assert_eq!(
            canonicalize_url("https://example.com/").as_deref(),
            Some("https://example.com/")
        );
        assert_eq!(canonicalize_url("javascript:void(0)"), None);
        assert_eq!(canonicalize_url("https://twitter.com/x"), None);

        let mk = |id: usize, domain: &str, url: &str, outlinks: &[&str]| Doc {
            id,
            url: url.to_string(),
            domain: domain.to_string(),
            title: "t".to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: String::new(),
            lang: String::new(),
            published_at: String::new(),
            outlinks: outlinks.iter().map(|s| s.to_string()).collect(),
            unsafe_flag: false,
        };
        let docs = vec![
            mk(0, "example.com", "https://example.com/", &[
                "https://example.com/news/a",
                "https://example.com/news/b",
                "https://example.com/tag/x",
                "https://example.com/a.jpg",
                "https://other.com/page",
            ]),
            mk(1, "example.com", "https://example.com/news/a", &[
                "https://example.com/news/c",
                "https://www.example.com/news/c",
                "https://example.com/news/b",
            ]),
        ];
        let cands = internal_page_candidates(&docs, 10);
        let urls: Vec<&str> = cands.iter().map(|c| c.0.as_str()).collect();
        assert!(urls.contains(&"https://example.com/news/b"));
        assert!(urls.contains(&"https://example.com/news/c"));
        assert!(cands.iter().all(|c| c.1 == "example.com"));
        assert!(!urls.iter().any(|u| u.contains("tag") || u.contains(".jpg") || u.contains("other.com")));
        // news/b is linked from two pages, so ranks above c (one link).
        assert_eq!(cands[0].0, "https://example.com/news/b");
    }

    #[test]
    fn extract_prefers_main_content_over_chrome() {
        let main_text = "متن اصلی خبر ".repeat(40);
        let html = format!(
            "<html><head><title>خبر</title></head><body>\
             <nav>منوی سایت</nav><main>{main_text}</main>\
             <aside>تبلیغ</aside><footer>فوتر</footer></body></html>"
        );
        let ex = extract(&html, "https://example.com/news/1");
        assert!(ex.body.contains("متن اصلی خبر"), "{}", &ex.body[..80.min(ex.body.len())]);
        assert!(!ex.body.contains("منوی سایت"), "nav leaked: {}", ex.body);
        assert!(!ex.body.contains("تبلیغ"));
        assert!(!ex.body.contains("فوتر"));
    }

    #[test]
    fn worker_plan_has_5_10_5_split() {
        let plan = role_plan(20, 5, 10, 5);
        assert_eq!(plan.len(), 20);
        assert_eq!(plan.iter().filter(|r| **r == CrawlRole::NewSite).count(), 5);
        assert_eq!(plan.iter().filter(|r| **r == CrawlRole::MainSection).count(), 10);
        assert_eq!(plan.iter().filter(|r| **r == CrawlRole::MiscPage).count(), 5);
        // Custom worker size always yields exactly that many roles.
        assert_eq!(role_plan(7, 2, 2, 2).len(), 7);
    }

    #[test]
    fn roles_classify_sites_sections_and_pagination() {
        assert_eq!(classify_role("https://example.com/", "outlink"), CrawlRole::NewSite);
        assert_eq!(classify_role("https://example.com/news", "page"), CrawlRole::MainSection);
        assert_eq!(classify_role("https://example.com/blog/", "page"), CrawlRole::MainSection);
        assert_eq!(classify_role("https://example.com/main", "page"), CrawlRole::MainSection);
        assert_eq!(classify_role("https://example.com/news/page2", "page"), CrawlRole::MiscPage);
        assert_eq!(classify_role("https://example.com/news/page/3", "page"), CrawlRole::MiscPage);
        assert_eq!(classify_role("https://example.com/blog/page-4", "page"), CrawlRole::MiscPage);
    }

    #[test]
    fn assign_role_batch_respects_quotas_then_spills() {
        let mk = |url: &str, src: &str| crate::store::QueueItem {
            url: url.into(),
            domain: "example.com".into(),
            depth: 1,
            priority: 1.0,
            source: src.into(),
        };
        let plan = role_plan(4, 1, 2, 1);
        let items = vec![
            mk("https://a.com/", "outlink"),
            mk("https://a.com/", "outlink"),
            mk("https://a.com/news", "page"),
            mk("https://a.com/news/page2", "page"),
            mk("https://a.com/article", "page"),
        ];
        let out = assign_role_batch(items, &plan);
        assert_eq!(out.len(), 4);
        // All claims are kept except those beyond pool capacity.
        assert!(out.iter().any(|(_, r)| *r == CrawlRole::NewSite));
        assert!(out.iter().any(|(_, r)| *r == CrawlRole::MainSection));
    }
}

#[cfg(test)]
mod crawl_seed_demand_tests {
    use super::*;

    #[test]
    fn gap_terms_extracts_persian_and_transliteration_aliases() {
        let qs = vec![
            "ماینکرفت چیست".to_string(),
            "آموزش پایتون".to_string(),
            "the a".to_string(),
        ];
        let g = gap_terms(&qs, 16);
        assert!(g.contains(&"ماینکرفت".to_string()));
        assert!(g.contains(&"پایتون".to_string()));
        assert!(!g.contains(&"چیست".to_string()));
        assert!(!g.iter().any(|t| t == "the" || t == "a"));
        assert!(g.iter().any(|t| t.contains("mayn") || t.contains("kra") || t.chars().all(|c| c.is_ascii_alphanumeric())));
    }

    #[test]
    fn demand_boost_scores_matching_urls_and_decoded_paths() {
        let gaps = gap_terms(&vec!["minecraft download tutorial".to_string()], 16);
        let hit = demand_boost("https://example.ir/minecraft/download", &gaps);
        assert!(hit > 0.0);
        let miss = demand_boost("https://example.ir/about", &gaps);
        assert_eq!(miss, 0.0);
        let fa = demand_boost(
            "https://fa.example.ir/%D9%85%D8%A7%DB%8C%D9%86%DA%A9%D8%B1%D9%81%D8%AA",
            &["ماینکرفت".to_string()],
        );
        assert!(fa > 0.0);
        assert_eq!(demand_boost("https://x.ir/", &[]), 0.0);
    }

    #[test]
    fn round_robin_caps_domains_and_interleaves() {
        let items = vec![
            ("https://a.ir/1".into(), "a.ir".into(), 100.0),
            ("https://a.ir/2".into(), "a.ir".into(), 99.0),
            ("https://a.ir/3".into(), "a.ir".into(), 98.0),
            ("https://b.ir/1".into(), "b.ir".into(), 90.0),
            ("https://c.ir/1".into(), "c.ir".into(), 80.0),
        ];
        let out = round_robin_by_domain(items.clone(), 2, 10);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0].1, "a.ir");
        assert_eq!(out[1].1, "b.ir");
        assert_eq!(out[2].1, "c.ir");
        assert_eq!(out[3].1, "a.ir");
        let capped = round_robin_by_domain(items, 1, 10);
        assert_eq!(capped.len(), 3);
        assert!(round_robin_by_domain(Vec::new(), 3, 10).is_empty());
    }

    #[test]
    fn productivity_boost_and_stale_seed_skip() {
        assert_eq!(productivity_boost(-1.0), 0.0);
        assert_eq!(productivity_boost(0.5), 10.0);
        assert_eq!(productivity_boost(3.0), 20.0);
        let stale: std::collections::HashSet<String> =
            ["example.ir".to_string()].into_iter().collect();
        assert!(skip_stale_seed("www.example.ir", &stale, 0.0));
        assert!(!skip_stale_seed("www.example.ir", &stale, 18.0));
        assert!(!skip_stale_seed("fresh.ir", &stale, 0.0));
    }

    #[test]
    fn discover_frontier_links_finds_deep_pages_and_new_hosts() {
        let doc = Doc {
            id: 1,
            url: "https://example.ir/".into(),
            domain: "example.ir".into(),
            title: "خانه".into(),
            meta_desc: String::new(),
            headings: String::new(),
            body: "body".into(),
            lang: "fa".into(),
            published_at: String::new(),
            outlinks: vec![
                "https://example.ir/news".into(),
                "https://example.ir/news/1".into(),
                "https://example.ir/news/1".into(),
                "https://example.ir/tag/foo".into(),
                "https://example.ir/wp-admin".into(),
                "https://example.ir/image.jpg".into(),
                "https://other.ir/".into(),
                "https://other.ir/about".into(),
                "https://twitter.com/example".into(),
                "https://mailchimp.com/".into(),
                "https://aparat.com/video".into(),
                "https://known.ir/page".into(),
            ],
            unsafe_flag: false,
        };
        let known_urls: std::collections::HashSet<String> =
            ["https://example.ir/already".to_string()].into_iter().collect();
        let known_domains: std::collections::HashSet<String> =
            ["known.ir".to_string()].into_iter().collect();
        let (internal, external) =
            discover_frontier_links(&doc, &known_urls, &known_domains, &doc.url, 10, 10);
        let urls: Vec<&str> = internal.iter().map(|(u, _)| u.as_str()).collect();
        assert_eq!(urls, vec!["https://example.ir/news", "https://example.ir/news/1"]);
        assert!(internal.iter().all(|(_, d)| d == "example.ir"));
        let hosts: Vec<&str> = external.iter().map(|(_, h)| h.as_str()).collect();
        assert_eq!(hosts, vec!["other.ir", "aparat.com"]);
        assert_eq!(external[0].0, "https://other.ir/");
        assert_eq!(external[1].0, "https://aparat.com/");
        assert!(is_persian_external_host("news.ir"));
        assert!(is_persian_external_host("digikala.com"));
        assert!(!is_persian_external_host("mailchimp.com"));
        assert!(!is_persian_external_host("zapier.com"));
    }
}
