//! Crawl intelligence & frontier policy (pure, unit-testable).
//!
//! This module is the brain behind link discovery and deep site crawling:
//! anchor/rel extraction, robots.txt groups (Allow/Disallow/Crawl-delay/
//! Sitemap/Request-rate), RSS/Atom feed URL extraction, sitemap entry parsing
//! (loc/lastmod/priority), tracking-parameter stripping, crawl-trap detection,
//! URL quality/priority scoring, JSON-LD URL mining and content near-duplicate
//! detection via 64-bit SimHash + shingle Jaccard.

use reqwest::Url;
use scraper::{Html, Selector};
use std::collections::HashSet;

/// One outbound link with its crawl context (anchor text and rel hints).
#[derive(Debug, Clone, PartialEq)]
pub struct LinkMeta {
    pub url: String,
    pub anchor: String,
    pub rel: String,
    pub title: String,
    /// True when the anchor sits inside `nav`/`header`/`footer` chrome.
    pub navigational: bool,
}

/// Extract outbound links with anchor text, `rel` and nav-chrome context.
pub fn extract_links(html: &str, base_url: &str) -> Vec<LinkMeta> {
    let doc = Html::parse_document(html);
    let base = match Url::parse(base_url) {
        Ok(b) => b,
        Err(_) => return Vec::new(),
    };
    let sel = Selector::parse("a[href]").expect("static selector");
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for a in doc.select(&sel) {
        let Some(href) = a.value().attr("href") else { continue };
        let Ok(u) = base.join(href) else { continue };
        if u.scheme() != "http" && u.scheme() != "https" {
            continue;
        }
        let url = u.to_string();
        if !seen.insert(url.clone()) {
            continue;
        }
        let anchor: String = a
            .text()
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let anchor: String = anchor.chars().take(160).collect();
        let rel = a
            .value()
            .attr("rel")
            .unwrap_or("")
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let title = a
            .value()
            .attr("title")
            .unwrap_or("")
            .chars()
            .take(160)
            .collect::<String>();
        let navigational = a.ancestors().any(|n| match n.value() {
            scraper::Node::Element(e) => matches!(e.name(), "nav" | "header" | "footer"),
            _ => false,
        });
        out.push(LinkMeta { url, anchor, rel, title, navigational });
    }
    out
}

/// Feed URLs advertised in `<link rel="alternate" type="application/rss+xml"
/// | "application/atom+xml">`.
pub fn extract_feed_urls(html: &str, base_url: &str) -> Vec<String> {
    let doc = Html::parse_document(html);
    let base = match Url::parse(base_url) {
        Ok(b) => b,
        Err(_) => return Vec::new(),
    };
    let sel = Selector::parse("link[rel~=\"alternate\"][href]").expect("static selector");
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for n in doc.select(&sel) {
        let ty = n.value().attr("type").unwrap_or("").to_lowercase();
        if !(ty.contains("rss") || ty.contains("atom")) {
            continue;
        }
        let Some(href) = n.value().attr("href") else { continue };
        if let Ok(u) = base.join(href) {
            if (u.scheme() == "http" || u.scheme() == "https") && seen.insert(u.to_string()) {
                out.push(u.to_string());
            }
        }
    }
    out
}

/// Parse `<meta name="robots">` / `googlebot` directives for this page.
/// Returns `(noindex, nofollow)`.
pub fn parse_robots_meta(html: &str) -> (bool, bool) {
    let doc = Html::parse_document(html);
    let sel = Selector::parse("meta[name]").expect("static selector");
    let mut noindex = false;
    let mut nofollow = false;
    for n in doc.select(&sel) {
        let name = n.value().attr("name").unwrap_or("").to_lowercase();
        if name != "robots" && name != "googlebot" && name != "bingbot" {
            continue;
        }
        let content = n.value().attr("content").unwrap_or("").to_lowercase();
        for part in content.split([',', ' ', ';']) {
            match part.trim() {
                "none" => {
                    noindex = true;
                    nofollow = true;
                }
                "noindex" => noindex = true,
                "nofollow" => nofollow = true,
                _ => {}
            }
        }
    }
    (noindex, nofollow)
}

/// Canonical URL declared by `<link rel="canonical">`, resolved against base.
pub fn extract_canonical(html: &str, base_url: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    let base = Url::parse(base_url).ok()?;
    let sel = Selector::parse("link[rel~=\"canonical\"][href]").expect("static selector");
    let n = doc.select(&sel).next()?;
    let href = n.value().attr("href")?;
    let u = base.join(href).ok()?;
    if u.scheme() == "http" || u.scheme() == "https" {
        Some(u.to_string())
    } else {
        None
    }
}

/// Mine absolute URLs embedded in JSON-LD blocks (article URLs, item URLs,
/// breadcrumb targets). Social/schema boilerplate hosts are left to the
/// caller's host filter.
pub fn extract_jsonld_urls(html: &str, base_url: &str) -> Vec<String> {
    let base = match Url::parse(base_url) {
        Ok(b) => b,
        Err(_) => return Vec::new(),
    };
    let doc = Html::parse_document(html);
    let sel = Selector::parse("script[type=\"application/ld+json\"]").expect("static selector");
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for s in doc.select(&sel) {
        let text = s.text().collect::<Vec<_>>().join(" ");
        for raw in json_string_urls(&text) {
            if let Ok(u) = base.join(&raw) {
                if (u.scheme() == "http" || u.scheme() == "https") && seen.insert(u.to_string()) {
                    out.push(u.to_string());
                }
            }
        }
    }
    out
}

fn json_string_urls(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("http://").or_else(|| rest.find("https://")) {
        let tail = &rest[i..];
        let end = tail
            .find(|c: char| c == '"' || c == '\\' || c == '\'' || c == ' ' || c == ')' || c == '>')
            .unwrap_or(tail.len());
        let u = tail[..end].trim();
        if u.len() > 8 && u.len() < 2048 {
            out.push(u.to_string());
        }
        rest = &tail[end.max(1)..];
    }
    out
}

// ---------------------------------------------------------------------------
// robots.txt (group-aware: Allow/Disallow/Crawl-delay/Sitemap/Request-rate)

#[derive(Debug, Clone, Default)]
pub struct RobotsRules {
    /// Longest-match semantics: more specific rule wins; Allow wins ties.
    pub rules: Vec<(bool, String)>,
    pub crawl_delay_ms: Option<u64>,
    pub sitemaps: Vec<String>,
    pub request_rate: Option<(u32, u64)>,
    pub agent: String,
}

fn robots_pattern_match(pattern: &str, target: &str) -> bool {
    let pat = pattern.trim();
    if pat.is_empty() {
        return false;
    }
    let anchored_end = pat.ends_with('$');
    let pat = pat.trim_end_matches('$');
    if !pat.contains('*') {
        return if anchored_end {
            target == pat
        } else {
            target.starts_with(pat)
        };
    }
    let mut pos = 0usize;
    let parts: Vec<&str> = pat.split('*').collect();
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            if !target.starts_with(part) {
                return false;
            }
            pos = part.len();
            continue;
        }
        match target[pos..].find(part) {
            Some(j) => pos += j + part.len(),
            None => return false,
        }
    }
    if anchored_end {
        let last = parts.last().copied().unwrap_or("");
        pos == target.len() || last.is_empty()
    } else {
        true
    }
}

/// Parse robots.txt, selecting the most specific matching user-agent group
/// (`begin*` matches `User-agent: Begin`), falling back to `*`. Supports
/// multiple groups for one agent, Allow precedence, wildcard `*`, `$`, and
/// guards the standard 500 KiB parse budget.
pub fn parse_robots(text: &str, agent: &str) -> RobotsRules {
    let agent = agent.to_lowercase();
    let truncated: String = text.chars().take(512 * 1024).collect();
    #[derive(Default, Clone)]
    struct Group {
        agents: Vec<String>,
        rules: Vec<(bool, String)>,
        crawl_delay_ms: Option<u64>,
        request_rate: Option<(u32, u64)>,
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut cur = Group::default();
    let mut in_rules = false;
    let mut sitemaps: Vec<String> = Vec::new();
    let flush = |cur: &mut Group, groups: &mut Vec<Group>| {
        if !cur.agents.is_empty() || !cur.rules.is_empty() {
            groups.push(std::mem::take(cur));
        }
    };
    for line in truncated.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((k, v)) = line.split_once(':') else { continue };
        let key = k.trim().to_lowercase();
        let val = v.trim();
        match key.as_str() {
            "user-agent" => {
                if in_rules {
                    flush(&mut cur, &mut groups);
                    in_rules = false;
                }
                cur.agents.push(val.to_lowercase());
            }
            "disallow" | "allow" => {
                in_rules = true;
                if !val.is_empty() {
                    cur.rules.push((key == "allow", val.to_string()));
                }
            }
            "crawl-delay" => {
                in_rules = true;
                if let Ok(secs) = val.parse::<f64>() {
                    cur.crawl_delay_ms =
                        Some(((secs.max(0.0)) * 1000.0).round() as u64);
                }
            }
            "request-rate" => {
                in_rules = true;
                let mut it = val.split('/');
                if let (Some(n), Some(secs)) = (it.next(), it.next()) {
                    if let (Ok(n), Ok(s)) = (n.trim().parse::<u32>(), secs.trim().parse::<u64>()) {
                        if n > 0 && s > 0 {
                            cur.request_rate = Some((n, s));
                        }
                    }
                }
            }
            "sitemap" => {
                if !val.is_empty() {
                    sitemaps.push(val.to_string());
                }
            }
            _ => {}
        }
    }
    flush(&mut cur, &mut groups);

    let agent_matches = |rule_agent: &str| -> usize {
        if rule_agent == "*" {
            1
        } else if agent.starts_with(rule_agent) || rule_agent.contains(&agent) {
            rule_agent.len() + 2
        } else {
            0
        }
    };
    let mut best = 0usize;
    for g in &groups {
        for a in &g.agents {
            best = best.max(agent_matches(a));
        }
    }
    let mut out = RobotsRules { agent: agent.clone(), ..Default::default() };
    if best > 0 {
        for g in &groups {
            if g.agents.iter().any(|a| agent_matches(a) == best) {
                out.rules.extend(g.rules.iter().cloned());
                if g.crawl_delay_ms.is_some() {
                    out.crawl_delay_ms = g.crawl_delay_ms;
                }
                if g.request_rate.is_some() {
                    out.request_rate = g.request_rate;
                }
            }
        }
    }
    let mut seen = HashSet::new();
    for s in sitemaps {
        if seen.insert(s.clone()) {
            out.sitemaps.push(s);
        }
    }
    out
}

/// Longest-match robots decision for `path_and_query` (starts with `/`).
pub fn robots_allows_policy(rules: &RobotsRules, path_and_query: &str) -> bool {
    let mut best_len: Option<usize> = None;
    let mut allowed = true;
    for (allow, pattern) in &rules.rules {
        if robots_pattern_match(pattern, path_and_query) {
            let len = pattern.trim_end_matches('$').len();
            let wins = match best_len {
                None => true,
                Some(l) if len > l => true,
                Some(l) if len == l => *allow && !allowed,
                Some(_) => false,
            };
            if wins {
                best_len = Some(len);
                allowed = *allow;
            }
        }
    }
    allowed
}

pub fn robots_match(pattern: &str, target: &str) -> bool {
    robots_pattern_match(pattern, target)
}

/// Backwards-compatible simple check for tests/old callers: raw robots text
/// allowed against `path?query`.
pub fn robots_allows(robots: &str, path_and_query: &str) -> bool {
    let rules = parse_robots(robots, "begardbot");
    robots_allows_policy(&rules, path_and_query)
}

// ---------------------------------------------------------------------------
// URL analysis: tracking params, utility paths, traps, article/section scores

/// Query parameters that only track users/campaigns and never change content.
pub fn is_tracking_param(name: &str) -> bool {
    let k = name.to_ascii_lowercase();
    k.starts_with("utm_")
        || matches!(
            k.as_str(),
            "fbclid"
                | "gclid"
                | "yclid"
                | "msclkid"
                | "mc_cid"
                | "mc_eid"
                | "ref"
                | "ref_src"
                | "ref_url"
                | "source"
                | "campaign"
                | "igshid"
                | "si"
                | "s"
                | "spm"
                | "mkt_tok"
                | "_ga"
                | "_gl"
                | "vero_id"
                | "oly_enc_id"
                | "oly_anon_id"
        )
}

/// Query parameters that almost always create infinite/duplicate spaces or
/// ephemeral sessions (crawl traps). Returns a short reason.
pub fn query_trap_reason(url: &Url) -> Option<&'static str> {
    for (k, v) in url.query_pairs() {
        let k = k.to_ascii_lowercase();
        match k.as_str() {
            "replytocom" => return Some("replytocom"),
            "phpsessid" | "sessionid" | "sid" | "jsessionid" | "aspsessionid" => {
                return Some("session-id")
            }
            "share" | "print" | "printpage" | "print_view" | "amp" | "output" => {
                return Some("share/print")
            }
            "add_to_cart" | "add-to-cart" | "remove_item" | "undo_item" | "wc-ajax" => {
                return Some("cart-action")
            }
            "p" | "page" | "paged" | "start" | "offset" => {
                // Pagination is crawlable up to a sane depth.
                if let Ok(n) = v.parse::<u32>() {
                    if n > 100 {
                        return Some("deep-pagination");
                    }
                }
            }
            "orderby" | "sort" | "filter" | "view" | "layout" | "mobile" => {
                return Some("sort/view-variant")
            }
            _ => {}
        }
    }
    None
}

/// Paths that are boilerplate / non-content for a search index.
pub fn is_utility_path(url: &Url) -> Option<&'static str> {
    let path = url.path().to_lowercase();
    let p = path.trim_end_matches('/');
    for (needle, reason) in [
        ("/tag/", "tag-archive"),
        ("/tags/", "tag-archive"),
        ("/category/", "category-archive"),
        ("/categories/", "category-archive"),
        ("/author/", "author-archive"),
        ("/authors/", "author-archive"),
        ("/search", "search-results"),
        ("/wp-admin", "admin"),
        ("/wp-json", "wp-api"),
        ("/wp-login", "login"),
        ("/xmlrpc.php", "xmlrpc"),
        ("/login", "login"),
        ("/signin", "login"),
        ("/signup", "signup"),
        ("/register", "signup"),
        ("/logout", "logout"),
        ("/cart", "cart"),
        ("/checkout", "checkout"),
        ("/account", "account"),
        ("/profile", "profile"),
        ("/feed/", "feed"),
        ("/feeds/", "feed"),
        ("/rss", "feed"),
        ("/atom", "feed"),
        ("/cdn-cgi/", "cdn"),
        ("/wp-content/", "asset"),
        ("/wp-includes/", "asset"),
        ("/print/", "print"),
        ("/amp/", "amp"),
        ("/replytocom", "reply"),
    ] {
        if path.contains(needle) || (needle.ends_with("php") && p.ends_with(needle)) {
            return Some(reason);
        }
    }
    if let Some(seg) = path.rsplit('/').next() {
        if matches!(seg, "feed" | "rss" | "atom" | "login" | "signup" | "cart" | "checkout") {
            return Some("utility-endpoint");
        }
    }
    None
}

/// Non-indexable binary/asset/feed extensions (lowercase, with dot).
pub fn is_asset_extension(url: &Url) -> bool {
    let path = url.path().to_lowercase();
    const EXT: &[&str] = &[
        ".jpg", ".jpeg", ".png", ".gif", ".webp", ".svg", ".ico", ".bmp", ".tiff", ".css",
        ".js", ".mjs", ".map", ".woff", ".woff2", ".ttf", ".eot", ".otf", ".zip", ".rar",
        ".7z", ".tar", ".gz", ".bz2", ".xz", ".mp4", ".webm", ".mkv", ".avi", ".mov", ".mp3",
        ".wav", ".ogg", ".flac", ".m4a", ".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt",
        ".pptx", ".xml", ".json", ".rss", ".atom", ".ics", ".exe", ".msi", ".apk", ".dmg",
    ];
    EXT.iter().any(|e| path.ends_with(e))
}

/// Detect crawl traps inside a URL's path: repeated segment sequences
/// (`/a/b/a/b/...`), excessive depth/length, calendar loops, numeric/article
/// ID storms and session path ids. Returns a reason when trapped.
pub fn path_trap_reason(url: &Url) -> Option<&'static str> {
    let path = url.path();
    if path.len() > 600 {
        return Some("url-too-long");
    }
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() > 18 {
        return Some("path-too-deep");
    }
    // Repeating n-gram pattern of path segments.
    for n in 2..=4 {
        if segs.len() >= n * 3 {
            let pat = &segs[..n];
            let mut repeats = 1usize;
            let mut i = n;
            while i + n <= segs.len() && &segs[i..i + n] == pat {
                repeats += 1;
                i += n;
            }
            if repeats >= 3 {
                return Some("repeating-path");
            }
        }
        // Any repeated n-gram anywhere (e.g. /x/a/b/y/a/b).
        let mut seen: HashSet<&[&str]> = HashSet::new();
        for w in segs.windows(n) {
            if !seen.insert(w) {
                return Some("duplicate-segments");
            }
        }
    }
    let digits = segs
        .iter()
        .filter(|s| s.len() >= 6 && s.chars().all(|c| c.is_ascii_digit()))
        .count();
    if digits >= 3 {
        return Some("numeric-id-chain");
    }
    if path.contains("//") {
        return Some("double-slash");
    }
    None
}

/// Depth of the URL path (root = 0).
pub fn path_depth(url: &Url) -> usize {
    url.path().split('/').filter(|s| !s.is_empty()).count()
}

/// Does the path look like an article/content detail page?
pub fn is_article_like(url: &Url) -> bool {
    let segs: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return false;
    }
    let last = segs[segs.len() - 1].to_lowercase();
    if last.len() < 3 {
        return false;
    }
    if matches!(last.as_str(), "index.html" | "index.php" | "default.aspx" | "home") {
        return false;
    }
    let has_slug = last.contains('-') || last.contains('_') || last.chars().count() >= 14;
    let has_date = segs.iter().any(|s| s.len() == 4 && s.chars().all(|c| c.is_ascii_digit()));
    let has_num_id = last.chars().any(|c| c.is_ascii_digit()) && segs.len() >= 2;
    segs.len() >= 2 && (has_slug || has_date || has_num_id)
}

/// Section/hub page: one path segment with no file extension.
pub fn is_section_hub(url: &Url) -> bool {
    let segs: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() != 1 {
        return false;
    }
    let s = segs[0];
    !s.contains('.') && s.len() >= 2 && s.len() <= 40
}

/// Anchor text that signals valuable editorial/content targets.
pub fn anchor_value(anchor: &str) -> f64 {
    let a = anchor.trim();
    if a.is_empty() {
        return 0.0;
    }
    let lower = a.to_lowercase();
    const CONTENT: &[&str] = &[
        "خبر", "اخبار", "مقاله", "مطلب", "آموزش", "دانلود", "برنامه", "نرم افزار", "نرمافزار",
        "راهنما", "بیشتر", "ادامه", "مشاهده", "جزئیات", "مستند", "گزارش", "تحلیل", "بررسی",
        "news", "article", "post", "blog", "guide", "tutorial", "docs", "documentation",
        "download", "read more", "more", "learn", "review", "story", "report",
    ];
    let hit = CONTENT.iter().any(|w| lower.contains(w));
    let len = a.chars().count();
    let mut score = 0.0;
    if hit {
        score += 1.4;
    }
    if (8..=90).contains(&len) {
        score += 0.5;
    } else if len < 3 {
        score -= 0.4;
    }
    if lower == "بیشتر" || lower == "ادامه" || lower == "more" || lower == "read more" {
        score -= 0.3; // generic but still content-ish
    }
    score
}

/// Relative crawl priority of a link for a site being crawled. Returns `None`
/// for URLs the frontier should never enqueue (traps, assets, utility pages).
pub fn score_link(
    raw: &str,
    seed_host: &str,
    anchor: &str,
    rel: &str,
    navigational: bool,
) -> Option<f64> {
    let mut u = Url::parse(raw).ok()?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return None;
    }
    if let Some(r) = query_trap_reason(&u) {
        let _ = r;
        return None;
    }
    if let Some(r) = path_trap_reason(&u) {
        let _ = r;
        return None;
    }
    if is_asset_extension(&u) || is_utility_path(&u).is_some() {
        return None;
    }
    let host = u
        .host_str()
        .unwrap_or("")
        .trim_start_matches("www.")
        .to_lowercase();
    let internal = host == seed_host.trim_start_matches("www.").to_lowercase();
    let depth = path_depth(&u);
    let mut score = 5.0;
    if depth == 0 {
        score += if internal { 2.0 } else { 9.0 };
    } else if depth == 1 {
        score += 3.0;
    } else {
        score += 4.0 + (depth.min(6) as f64) * 0.25;
    }
    if is_article_like(&u) {
        score += 7.0;
    } else if is_section_hub(&u) {
        score += 2.5;
    }
    if u.path().starts_with("/topic/") {
        score += 1.0;
    }
    // Article-looking paths with ISO/Jalali-ish dates are fresh content.
    if u.path().contains("/20") {
        score += 1.0;
    }
    score += anchor_value(anchor);
    let rel = rel.to_lowercase();
    if rel.contains("nofollow") || rel.contains("sponsored") || rel.contains("ugc") {
        score -= 5.0;
    }
    if rel.contains("nofollow") && internal {
        score -= 1.0; // internal nofollow often paginated/utility
    }
    if navigational {
        score -= 0.6;
    }
    if !internal {
        // External links from deep pages are usually citations; homepages
        // from any page are site-discovery candidates.
        score += if depth <= 1 { 0.6 } else { 0.0 };
    }
    // Query strings with content ids are slightly costly (dup risk).
    if u.query().is_some() {
        score -= 2.0;
    }
    // Normalize tracking params so score is stable.
    let pairs: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| !is_tracking_param(k))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if pairs.is_empty() && u.query().is_some() {
        u.set_query(None);
    }
    Some(score.max(0.0))
}

/// Discover feed URLs from well-known paths merged with advertised ones.
pub fn feed_candidates(origin_or_base: &str, advertised: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for u in advertised {
        if seen.insert(u.clone()) {
            out.push(u.clone());
        }
    }
    if let Ok(base) = Url::parse(origin_or_base) {
        let origin = format!(
            "{}://{}/",
            base.scheme(),
            base.host_str().unwrap_or("")
        );
        for p in ["feed", "rss.xml", "rss", "atom.xml", "feed.xml", "index.xml", "rss/"] {
            let u = format!("{origin}{p}");
            if seen.insert(u.clone()) {
                out.push(u);
            }
        }
    }
    out.truncate(16);
    out
}

/// Parse RSS 2.0 `<item><link>` and Atom `<entry><link href=...>` URLs.
pub fn parse_feed_links(xml: &str, base_url: &str) -> Vec<String> {
    let base = Url::parse(base_url).ok();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |raw: &str| {
        let raw = raw
            .trim()
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&#38;", "&");
        if raw.is_empty() {
            return;
        }
        let resolved = base
            .as_ref()
            .and_then(|b| b.join(&raw).ok())
            .map(|u| u.to_string())
            .unwrap_or(raw);
        if (resolved.starts_with("http://") || resolved.starts_with("https://"))
            && seen.insert(resolved.clone())
        {
            out.push(resolved);
        }
    };
    // RSS items: <link>...</link> inside <item>.
    let mut rest = xml;
    while let Some(i) = rest.find("<item") {
        let body = &rest[i..];
        let end = body.find("</item>").unwrap_or(body.len());
        let item = &body[..end];
        if let Some(s) = item.find("<link>") {
            let after = &item[s + 6..];
            if let Some(e) = after.find("</link>") {
                push(&after[..e]);
            }
        } else if let Some(s) = item.find("href=") {
            let after = &item[s + 5..];
            let q = after.chars().next().unwrap_or('"');
            if let Some(e) = after[1..].find(q) {
                push(&after[1..1 + e]);
            }
        }
        rest = &body[end..];
    }
    // Atom entries: <link rel="alternate" href="..."> or bare <link href=...>.
    let mut rest = xml;
    while let Some(i) = rest.find("<entry") {
        let body = &rest[i..];
        let end = body.find("</entry>").unwrap_or(body.len());
        let entry = &body[..end];
        let mut erest = entry;
        while let Some(ls) = erest.find("<link") {
            let tag_rest = &erest[ls..];
            let tag_end = tag_rest.find('>').unwrap_or(tag_rest.len());
            let tag = &tag_rest[..tag_end];
            if let Some(hs) = tag.find("href=") {
                let after = &tag[hs + 5..];
                let q = after.chars().next().unwrap_or('"');
                if let Some(e) = after[1..].find(q) {
                    let href = &after[1..1 + e];
                    // Skip media/enclosure links.
                    if !tag.to_lowercase().contains("rel=\"enclosure\"") {
                        push(href);
                    }
                }
            }
            erest = &tag_rest[tag_end.min(tag_rest.len())..];
            if tag_end == 0 {
                break;
            }
            if erest.is_empty() {
                break;
            }
        }
        rest = &body[end..];
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct SitemapEntry {
    pub loc: String,
    pub lastmod: String,
    pub priority: f64,
    pub changefreq: String,
}

/// Parse `<url>` entries from a sitemap XML with lastmod/priority/changefreq.
pub fn parse_sitemap_entries(xml: &str) -> Vec<SitemapEntry> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<url>") {
        let body = &rest[i + 5..];
        let end = body.find("</url>").unwrap_or(body.len());
        let block = &body[..end];
        if let Some(loc) = tag_value(block, "loc") {
            let lastmod = tag_value(block, "lastmod").unwrap_or_default();
            let priority = tag_value(block, "priority")
                .and_then(|p| p.parse::<f64>().ok())
                .unwrap_or(0.5);
            let changefreq = tag_value(block, "changefreq").unwrap_or_default();
            out.push(SitemapEntry { loc, lastmod, priority, changefreq });
        }
        rest = &body[end..];
    }
    out
}

fn tag_value(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let s = block.find(&open)?;
    let after = &block[s + open.len()..];
    let e = after.find(&close)?;
    let v = after[..e]
        .trim()
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#38;", "&");
    if v.is_empty() { None } else { Some(v) }
}

/// Parse `<sitemap><loc>` entries of a sitemap index.
pub fn parse_sitemap_index(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !xml.contains("<sitemapindex") {
        return out;
    }
    let mut rest = xml;
    while let Some(i) = rest.find("<sitemap>") {
        let body = &rest[i + 9..];
        let end = body.find("</sitemap>").unwrap_or(body.len());
        if let Some(loc) = tag_value(&body[..end], "loc") {
            out.push(loc);
        }
        rest = &body[end..];
    }
    out
}

/// Order sitemap entries: explicit priority/lastmod, article-like URLs first.
pub fn rank_sitemap_entries(entries: &mut Vec<SitemapEntry>) {
    entries.sort_by(|a, b| {
        let score = |e: &SitemapEntry| -> f64 {
            let mut s = e.priority * 5.0;
            if let Ok(u) = Url::parse(&e.loc) {
                if is_article_like(&u) {
                    s += 3.0;
                }
                if is_section_hub(&u) {
                    s += 1.0;
                }
                if is_asset_extension(&u) {
                    s -= 10.0;
                }
            }
            if !e.lastmod.is_empty() {
                s += 1.0;
            }
            s
        };
        score(b)
            .partial_cmp(&score(a))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.loc.cmp(&b.loc))
    });
}

// ---------------------------------------------------------------------------
// Near-duplicate detection (SimHash + shingle Jaccard)

/// 64-bit FNV-1a.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Content fingerprint (whitespace-normalized body text).
pub fn content_hash(text: &str) -> u64 {
    let norm = text.split_whitespace().collect::<Vec<_>>().join(" ");
    fnv1a64(norm.as_bytes())
}

fn shingles(text: &str, k: usize) -> Vec<u64> {
    let toks: Vec<String> = text
        .split_whitespace()
        .map(|w| w.to_lowercase())
        .filter(|w| w.chars().count() > 1)
        .collect();
    if toks.is_empty() {
        return Vec::new();
    }
    if toks.len() < k {
        return vec![fnv1a64(toks.join(" ").as_bytes())];
    }
    toks.windows(k)
        .map(|w| fnv1a64(w.join(" ").as_bytes()))
        .collect()
}

/// 64-bit SimHash of 4-word shingles (char-width agnostic).
pub fn simhash(text: &str) -> u64 {
    let mut v = [0i32; 64];
    for h in shingles(text, 4) {
        for (bit, slot) in v.iter_mut().enumerate() {
            if (h >> bit) & 1 == 1 {
                *slot += 1;
            } else {
                *slot -= 1;
            }
        }
    }
    let mut out = 0u64;
    for (bit, &x) in v.iter().enumerate() {
        if x > 0 {
            out |= 1u64 << bit;
        }
    }
    out
}

pub fn hamming_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Near-duplicate check: similar SimHash (distance <= 10) OR high shingle
/// Jaccard (>= 0.8) for short pages where SimHash is noisy.
pub fn is_near_duplicate(a_text: &str, b_text: &str) -> bool {
    let a = simhash(a_text);
    let b = simhash(b_text);
    if hamming_distance(a, b) <= 10 {
        return true;
    }
    let sa: HashSet<u64> = shingles(a_text, 4).into_iter().collect();
    let sb: HashSet<u64> = shingles(b_text, 4).into_iter().collect();
    if sa.is_empty() || sb.is_empty() {
        return false;
    }
    let inter = sa.intersection(&sb).count() as f64;
    let union = sa.union(&sb).count() as f64;
    inter / union >= 0.8
}

/// Canonical clean URL: drops tracking params, collapses duplicate slashes,
/// lowercases host, removes default ports and fragment, normalizes percent
/// encoding via `Url`, keeps meaningful query params sorted.
pub fn clean_url(raw: &str, strip_www: bool) -> Option<String> {
    let mut u = Url::parse(raw.trim()).ok()?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return None;
    }
    let host = u
        .host_str()?
        .trim_start_matches("www.")
        .to_lowercase();
    if strip_www || true {
        u.set_host(Some(&host)).ok()?;
    }
    u.set_fragment(None);
    let mut pairs: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| !is_tracking_param(k))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    pairs.sort();
    pairs.dedup();
    if pairs.is_empty() {
        u.set_query(None);
    } else {
        let mut qp = u.query_pairs_mut();
        qp.clear();
        qp.extend_pairs(pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    }
    let raw_path = u.path().to_string();
    let mut path = String::new();
    let mut prev_slash = false;
    for c in raw_path.chars() {
        if c == '/' {
            if !prev_slash {
                path.push(c);
            }
            prev_slash = true;
        } else {
            path.push(c);
            prev_slash = false;
        }
    }
    while path.len() > 1 && path.ends_with('/') {
        path.pop();
    }
    if path.is_empty() {
        path.push('/');
    }
    u.set_path(&path);
    Some(u.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_meta_anchor_rel_and_nav_context() {
        let html = r#"<html><body>
            <nav><a href="/news">اخبار</a></nav>
            <main><a href="/article/hello-world" rel="nofollow noopener" title="Hello">Read more about this topic</a>
            <a href="javascript:void(0)">x</a></main></body></html>"#;
        let links = extract_links(html, "https://example.com/");
        assert_eq!(links.len(), 2);
        assert!(links[0].navigational);
        assert_eq!(links[0].anchor, "اخبار");
        assert!(!links[1].navigational);
        assert!(links[1].rel.contains("nofollow"));
        assert_eq!(links[1].title, "Hello");
        assert!(links[1].url.ends_with("/article/hello-world"));
    }

    #[test]
    fn feeds_robots_canonical_jsonld() {
        let html = r#"<html><head>
            <title>t</title>
            <link rel="canonical" href="/canonical-page">
            <link rel="alternate" type="application/rss+xml" href="/feed.xml">
            <meta name="robots" content="noindex, nofollow">
            <script type="application/ld+json">{"url":"https://example.com/post/1","author":{"url":"https://other.org/a"}}</script>
            </head><body></body></html>"#;
        assert_eq!(extract_feed_urls(html, "https://example.com/x"), vec!["https://example.com/feed.xml"]);
        assert_eq!(extract_canonical(html, "https://example.com/x").as_deref(), Some("https://example.com/canonical-page"));
        assert_eq!(parse_robots_meta(html), (true, true));
        let j = extract_jsonld_urls(html, "https://example.com/x");
        assert!(j.contains(&"https://example.com/post/1".to_string()));
        assert!(j.contains(&"https://other.org/a".to_string()));
    }

    #[test]
    fn robots_groups_allow_precedence_crawl_delay_sitemaps() {
        let txt = "\
User-agent: *
Disallow: /private/
Allow: /private/public/
Crawl-delay: 1.5

User-agent: BegardBot
Disallow: /secret/
Sitemap: https://example.com/sitemap.xml
";
        let r = parse_robots(txt, "begardbot");
        assert!(!robots_allows_policy(&r, "/secret/x"));
        assert!(robots_allows_policy(&r, "/private/x")); // specific group wins, no wildcard rules merged
        assert_eq!(r.crawl_delay_ms, None);
        assert_eq!(r.sitemaps, vec!["https://example.com/sitemap.xml"]);

        let r2 = parse_robots(txt, "somebot");
        assert!(!robots_allows_policy(&r2, "/private/x"));
        assert!(robots_allows_policy(&r2, "/private/public/x"));
        assert_eq!(r2.crawl_delay_ms, Some(1500));

        let r3 = parse_robots("User-agent: *\nDisallow: *?s=\nDisallow: /*.pdf$\nAllow: /docs/\n", "x");
        assert!(!robots_allows_policy(&r3, "/?s=x"));
        assert!(!robots_allows_policy(&r3, "/a/b.pdf"));
        assert!(robots_allows_policy(&r3, "/docs/a.pdf"));
        assert!(robots_allows_policy(&r3, "/news/story-1"));
    }

    #[test]
    fn url_traps_utilities_assets_scoring() {
        let trap = |s: &str| {
            let u = Url::parse(s).unwrap();
            query_trap_reason(&u).or_else(|| path_trap_reason(&u))
        };
        assert_eq!(trap("https://e.com/p?replytocom=4"), Some("replytocom"));
        assert_eq!(trap("https://e.com/a/b/a/b/a/b"), Some("repeating-path"));
        assert_eq!(trap("https://e.com/?page=500"), Some("deep-pagination"));
        assert_eq!(trap("https://e.com/x?a=1"), None);
        let u = Url::parse("https://e.com/tag/foo").unwrap();
        assert_eq!(is_utility_path(&u), Some("tag-archive"));
        let pdf = Url::parse("https://e.com/doc.PDF").unwrap();
        assert!(is_asset_extension(&pdf));
        let art = Url::parse("https://e.com/news/2026/my-story-title").unwrap();
        assert!(is_article_like(&art));
        assert_eq!(path_depth(&art), 3);
        let hub = Url::parse("https://e.com/tech").unwrap();
        assert!(is_section_hub(&hub));
        assert!(anchor_value("آموزش پایتون") > 1.0);
        let score_article = score_link("https://e.com/news/2026/good-story", "e.com", "جدید", "", false).unwrap();
        let score_asset = score_link("https://e.com/img/x.jpg", "e.com", "", "", false);
        assert!(score_asset.is_none());
        assert!(score_article > 5.0);
        let score_home = score_link("https://other.com/", "e.com", "", "", false).unwrap();
        assert!(score_home > 5.0);
    }

    #[test]
    fn feed_sitemap_parsing_and_ranking() {
        let rss = r#"<rss><channel><item><link>https://e.com/p1</link></item>
            <item><link>https://e.com/p2?a=1&amp;b=2</link></item></channel></rss>"#;
        assert_eq!(parse_feed_links(rss, "https://e.com/"), vec!["https://e.com/p1", "https://e.com/p2?a=1&b=2"]);
        let atom = r#"<feed><entry><link rel="alternate" href="https://e.com/a1"/></entry>
            <entry><link rel="enclosure" href="https://e.com/x.mp3"/><link href="/a2"/></entry></feed>"#;
        assert_eq!(parse_feed_links(atom, "https://e.com/"), vec!["https://e.com/a1", "https://e.com/a2"]);
        let xml = r#"<urlset>
            <url><loc>https://e.com/</loc><priority>0.3</priority></url>
            <url><loc>https://e.com/news/my-story</loc><lastmod>2026-01-01</lastmod><priority>0.7</priority></url>
            <url><loc>https://e.com/cat</loc><changefreq>daily</changefreq></url>
        </urlset>"#;
        let mut entries = parse_sitemap_entries(xml);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[1].lastmod, "2026-01-01");
        rank_sitemap_entries(&mut entries);
        assert_eq!(entries[0].loc, "https://e.com/news/my-story");
        let index = "<sitemapindex><sitemap><loc>https://e.com/s1.xml</loc></sitemap></sitemapindex>";
        assert_eq!(parse_sitemap_index(index), vec!["https://e.com/s1.xml"]);
        let feeds = feed_candidates("https://e.com/base", &["https://e.com/custom-feed".to_string()]);
        assert_eq!(feeds[0], "https://e.com/custom-feed");
        assert!(feeds.iter().any(|f| f.ends_with("/rss.xml")));
    }

    #[test]
    fn clean_url_and_near_duplicate() {
        assert_eq!(
            clean_url("HTTPS://WWW.Example.com:443//news//a/?utm_source=x&b=2&a=1#frag", true).as_deref(),
            Some("https://example.com/news/a?a=1&b=2")
        );
        let a = "خبر مهم امروز درباره فناوری و هوش مصنوعی در ایران و جهان ادامه دارد ".repeat(20);
        let b = format!("{a} یک جمله اضافه");
        let c = "متن کاملا متفاوت درباره ورزش فوتبال و نتایج لیگ برتر ".repeat(20);
        assert!(is_near_duplicate(&a, &b));
        assert!(!is_near_duplicate(&a, &c));
        assert_eq!(content_hash("a  b\n c"), content_hash("a b c"));
    }
}
