//! Fast web-fetch tool for the AI agent.
//!
//! Instead of trusting only the short SERP snippet stored at crawl time, the
//! AI agent can fetch a top source page on demand, strip navigation/markup,
//! and extract the sentences most relevant to the question. Requests are
//! capped by a short timeout and a byte budget so answers stay fast.

use crate::tokenizer::{normalize, tokenize};
use std::collections::HashSet;

const MAX_HTML_BYTES: usize = 1_600_000;

fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let Some(semi) = rest.find(';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        if semi > 10 {
            out.push('&');
            rest = &rest[1..];
            continue;
        }
        let ent = &rest[1..semi];
        let decoded = match ent {
            "nbsp" => Some(' '),
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" | "#x27" => Some('\''),
            "zwnj" | "#8204" | "#x200c" => Some('\u{200C}'),
            "rlm" | "#8207" => Some('\u{200F}'),
            "lrm" | "#8206" => Some('\u{200E}'),
            "hellip" | "#8230" => Some('…'),
            "mdash" | "#8212" => Some('—'),
            "ndash" | "#8211" => Some('–'),
            "laquo" | "#171" => Some('«'),
            "raquo" | "#187" => Some('»'),
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
            rest = &rest[semi + 1..];
        } else if let Some(num) = ent
            .strip_prefix("#x")
            .or_else(|| ent.strip_prefix("#X"))
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse::<u32>().ok()))
            .and_then(char::from_u32)
        {
            out.push(num);
            rest = &rest[semi + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Strip script/style/svg blocks, comments and tags from HTML and return
/// readable, whitespace-collapsed text.
pub fn html_to_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut cleaned = String::with_capacity(html.len() / 2);
    let mut i = 0usize;
    let bytes = html.as_bytes();
    // Find the closing `>` of a tag while ignoring `>` inside quoted
    // attribute values (Wikipedia's data-mw JSON attributes contain raw
    // wiki markup; a naive search would leak it into the page text).
    let tag_end = |from: usize| -> Option<usize> {
        let b = html.as_bytes();
        let mut j = from + 1;
        let mut quote: u8 = 0;
        while j < b.len() {
            let ch = b[j];
            if quote != 0 {
                if ch == quote {
                    quote = 0;
                }
            } else if ch == b'\'' || ch == b'"' {
                quote = ch;
            } else if ch == b'>' {
                return Some(j);
            }
            j += 1;
        }
        None
    };
    let skip_tag = |open: &str, close: &str, from: usize| -> Option<usize> {
        let rest_low = &lower[from..];
        let start = rest_low.find(open)? + from;
        let after = start + open.len();
        let end = lower[after..].find(close)? + after;
        let gt = html[end..].find('>')? + end;
        Some(gt + 1)
    };
    while i < bytes.len() {
        if html[i..].starts_with("<!--") {
            if let Some(end) = html[i + 4..].find("-->") {
                i = i + 4 + end + 3;
                continue;
            }
            break;
        }
        if html[i..].starts_with('<') {
            let tail = &lower[i..];
            let mut skipped = false;
            for (open, close) in [
                ("<script", "</script"),
                ("<style", "</style"),
                ("<noscript", "</noscript"),
                ("<svg", "</svg"),
                ("<template", "</template"),
                ("<table", "</table"),
                ("<sup", "</sup"),
                ("<nav", "</nav"),
                ("<header", "</header"),
                ("<footer", "</footer"),
                ("<aside", "</aside"),
            ] {
                if tail.starts_with(open) {
                    if let Some(end) = skip_tag(open, close, i) {
                        i = end;
                        skipped = true;
                        break;
                    }
                }
            }
            if skipped {
                cleaned.push(' ');
                continue;
            }
            if let Some(end) = tag_end(i) {
                cleaned.push(' ');
                i = end + 1;
                continue;
            }
            break;
        }
        // Advance one UTF-8 char.
        let ch = html[i..].chars().next().unwrap();
        cleaned.push(ch);
        i += ch.len_utf8();
    }
    let decoded = decode_entities(&cleaned);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        cur.push(ch);
        if matches!(ch, '.' | '!' | '?' | '؟' | '؛' | '…' | '۔' | '\n') {
            let t = cur.trim();
            if t.chars().count() >= 12 {
                out.push(t.to_string());
            }
            cur.clear();
        }
    }
    let tail = cur.trim();
    if tail.chars().count() >= 12 {
        out.push(tail.to_string());
    }
    out
}

fn looks_like_nav(s: &str) -> bool {
    // Ignore standalone punctuation tokens ("،", ":", ")") when judging
    // whether a sentence is a short-word nav menu.
    let words: Vec<&str> = s
        .split_whitespace()
        .filter(|w| w.chars().any(|c| c.is_alphanumeric()))
        .collect();
    if words.len() <= 3 {
        return true;
    }
    let short = words
        .iter()
        .filter(|w| w.chars().filter(|c| c.is_alphanumeric()).count() <= 2)
        .count();
    short * 2 >= words.len()
}

/// Pick the sentences from fetched page text that best cover the query
/// terms, returned in original reading order within `max_chars`.
pub fn best_excerpt(text: &str, terms: &[String], max_chars: usize) -> String {
    // MediaWiki pages include a site notice ("از ویکی‌پدیا، دانشنامهٔ آزاد")
    // directly before the lead sentence with no punctuation, which would
    // otherwise glue it to the definition and get that sentence rejected.
    let mut cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    for marker in ["از ویکی‌پدیا، دانشنامهٔ آزاد", "از ویکی‌نبشته", "از ویکی‌واژه"] {
        if let Some(pos) = cleaned.rfind(marker) {
            cleaned = cleaned[pos + marker.len()..].to_string();
            break;
        }
    }
    if cleaned.contains("پرش به محتوا") {
        cleaned = cleaned.replace("پرش به محتوا", " ");
    }
    let clean = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        return String::new();
    }
    let want: Vec<String> = terms
        .iter()
        .map(|t| normalize(t).chars().filter(|&c| c != '\u{200C}').collect::<String>())
        .filter(|t| t.chars().count() >= 2)
        .collect();
    let sentences = split_sentences(&clean);
    if sentences.is_empty() {
        return clean.chars().take(max_chars).collect();
    }
    let mut scored: Vec<(usize, f64, String)> = Vec::new();
    for (i, s) in sentences.iter().enumerate() {
        if looks_like_nav(s) {
            continue;
        }
        let raw_low = s.to_lowercase();
        if ["پرش به محتوا", "ابهام‌زدایی", "ابهام زدایی", "برای دیگر کاربردها",
            "دانشنامهٔ آزاد", "بخش‌های صفحه", "از ویکی‌پدیا", "پرش به محتوا"]
            .iter()
            .any(|m| raw_low.contains(m))
        {
            continue;
        }
        let low = normalize(s);
        let flat: String = low.chars().filter(|&c| c != '\u{200C}').collect();
        let toks: HashSet<String> = tokenize(s).into_iter().collect();
        let mut hits = 0usize;
        for t in &want {
            if flat.contains(t.as_str()) {
                hits += 1;
            } else if toks.iter().any(|x| x.contains(t.as_str()) && t.chars().count() >= 3) {
                // Joined compounds (`جاوااسکریپت`) match split query terms.
                hits += 1;
            }
        }
        if hits == 0 {
            continue;
        }
        let starts_with_term = want.iter().any(|t| flat.starts_with(t.as_str()));
        let verb = [" است", " هست", " می‌", " شد", " کرد", " دارد", " برای", " is ", " are ", " can ", " the "]
            .iter()
            .any(|v| low.contains(v));
        let def_cue = ["عبارت است", "عبارتند از", "شاخه‌ای از", "شاخه ای از", "نوعی",
            "گفته می‌شود", "گفته می شود", "شناخته می‌شود", "تعریف", "به انگلیسی",
            "نامیده می‌شود", " است که", " هست که", " is a ", " is an ", "refers to", "defined as"]
            .iter()
            .any(|v| low.contains(v))
            || (low.contains(" یک ") && (low.contains(" است") || low.contains(" هست")));
        if !verb && !def_cue {
            continue;
        }
        if ["پرش به محتوا", "از ویکی‌پدیا", "برای دیگر کاربردها", "بخش‌های صفحه"]
            .iter()
            .any(|m| low.trim_start().starts_with(m))
        {
            continue;
        }
        let list_heavy = (s.matches('،').count() >= 5
            || s.matches(',').count() >= 5
            || s.matches('|').count() >= 1)
            && !def_cue;
        let len = s.chars().count() as f64;
        let cites = s.matches('[').count().min(4) as f64;
        let lead_bonus = (1.0 / (1.0 + i as f64 / 6.0)) * 1.2;
        let score = hits as f64 * 3.0
            + if verb { 1.0 } else { 0.0 }
            + if def_cue { 3.2 } else { 0.0 }
            + if starts_with_term { 1.4 } else { 0.0 }
            + lead_bonus
            + (len.min(180.0) / 420.0)
            - if list_heavy { 1.8 } else { 0.0 }
            - cites * 0.3;
        scored.push((i, score, s.clone()));
    }
    if scored.is_empty() {
        // No sentence matched the query: return nothing so the caller keeps
        // the indexed excerpt instead of raw page chrome / CSS.
        return String::new();
    }
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut chosen: Vec<(usize, String)> = Vec::new();
    let mut used: HashSet<String> = HashSet::new();
    let mut total = 0usize;
    for (idx, _, s) in scored {
        if chosen.len() >= 4 {
            break;
        }
        let key: String = normalize(&s).chars().filter(|c| c.is_alphanumeric()).take(40).collect();
        if key.is_empty() || !used.insert(key) {
            continue;
        }
        let len = s.chars().count();
        if total + len > max_chars && !chosen.is_empty() {
            continue;
        }
        total += len + 1;
        chosen.push((idx, s));
        if total >= max_chars {
            break;
        }
    }
    chosen.sort_by_key(|(idx, _)| *idx);
    let mut out = chosen
        .into_iter()
        .map(|(_, s)| s)
        .collect::<Vec<_>>()
        .join(" ");
    if out.chars().count() > max_chars {
        out = out.chars().take(max_chars).collect();
        out.push('…');
    }
    out
}

/// A fetched page reduced to readable text and title.
#[derive(Debug, Clone, Default)]
pub struct FetchedPage {
    pub url: String,
    pub title: String,
    pub text: String,
}

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

/// Reject loopback/private/link-local/reserved addresses at the IP level so
/// SSRF guards also cover hostnames that resolve to internal services and
/// literal IPv4/IPv6 addresses in any notation.
pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => is_blocked_ipv6(v6),
    }
}

fn is_blocked_ipv4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // CGNAT 100.64.0.0/10
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 192 && o[1] == 0 && o[2] == 2)
        // RFC 2544 benchmarking 198.18.0.0/15 is used as the fake-IP DNS pool
        // by local VPN/proxy clients (Clash, Arman VPN, ...), so allow it
        // except the local fake-IP gateway/DNS /30 (198.18.0.0-3). Blocking
        // the whole /15 would make every crawled hostname resolve to a
        // "blocked address" on such machines.
        || (o[0] == 198 && o[1] == 18 && o[2] == 0 && o[3] <= 3)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 240
}

fn is_blocked_ipv6(v6: Ipv6Addr) -> bool {
    if let Some(v4) = v6.to_ipv4_mapped() {
        return is_blocked_ipv4(v4);
    }
    let s = v6.segments();
    v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00 // unique local fc00::/7
        || (s[0] & 0xffc0) == 0xfe80 // link-local fe80::/10
        || (s[0] & 0xffc0) == 0xfec0 // site-local fec0::/10
        || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation 2001:db8::/32
        || (s[0] == 0x0064 && s[1] == 0xff9b) // NAT64 64:ff9b::/96
        || (s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0) // discard-only 100::/64
        || (s[0] == 0 && s[1] == 0) // deprecated IPv4-compatible ::/96
}

/// Reject loopback/private/link-local hosts so outbound fetchers can never
/// be pointed at internal services by a crafted query, seed, suggestion or
/// redirect. Hostname patterns are checked here; resolved addresses are
/// filtered by [`SafeResolver`] at connect time.
pub fn is_blocked_host(host: &str) -> bool {
    // Normalize first: surrounding whitespace, IPv6 brackets and a trailing
    // DNS root dot must not let " localhost. " or "[::1]." slip through.
    let lower = host.trim().to_lowercase();
    let h = lower
        .trim_end_matches('.')
        .trim_matches(['[', ']'])
        .trim_end_matches('.');
    if h.is_empty()
        || h.len() > 253
        || h == "localhost"
        || h.ends_with(".localhost")
        || h.ends_with(".local")
        || h.ends_with(".internal")
        || h.ends_with(".home.arpa")
    {
        return true;
    }
    // Literal IPv4/IPv6, including shorthand IPv4 forms the URL parser
    // normalizes (e.g. 2130706433 -> 127.0.0.1).
    if let Ok(ip) = h.parse::<IpAddr>() {
        return is_blocked_ip(ip);
    }
    if let Ok(ip) = h.parse::<Ipv4Addr>() {
        return is_blocked_ipv4(ip);
    }
    false
}

/// True only for public http(s) URLs without embedded credentials.
pub fn is_allowed_public_url(url: &reqwest::Url) -> bool {
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    match url.host_str() {
        Some(host) => !is_blocked_host(host),
        None => false,
    }
}

pub fn is_allowed_public_url_str(raw: &str) -> bool {
    reqwest::Url::parse(raw)
        .map(|u| is_allowed_public_url(&u))
        .unwrap_or(false)
}

/// Redirect policy that refuses hops to non-http(s) schemes or private,
/// loopback and link-local targets (including literal IPs) at every hop.
pub fn safe_redirect_policy(max_redirects: usize) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() > max_redirects {
            attempt.error("too many redirects")
        } else if !is_allowed_public_url(attempt.url()) {
            attempt.error("refused redirect to private or unsupported URL")
        } else {
            attempt.follow()
        }
    })
}

/// DNS resolver wrapper that drops loopback/private/link-local/reserved
/// addresses returned by DNS, closing the DNS-rebinding/redirect SSRF gap.
pub struct SafeResolver;

impl reqwest::dns::Resolve for SafeResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            if is_blocked_host(&host) {
                return Err("blocked host".into());
            }
            let addrs = tokio::net::lookup_host((host.as_str(), 0u16))
                .await
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })?;
            let safe: Vec<SocketAddr> = addrs
                .filter(|addr: &SocketAddr| !is_blocked_ip(addr.ip()))
                .collect();
            if safe.is_empty() {
                return Err("host resolves only to blocked addresses".into());
            }
            Ok(Box::new(safe.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Builder preconfigured with the SSRF-safe DNS resolver. Callers still set
/// timeouts/TLS/User-Agent and must use [`safe_redirect_policy`].
pub fn secure_client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder().dns_resolver2(Arc::new(SafeResolver))
}

fn extract_title(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let Some(start) = lower.find("<title") else {
        return String::new();
    };
    let Some(gt) = lower[start..].find('>') else {
        return String::new();
    };
    let body_start = start + gt + 1;
    let Some(end) = lower[body_start..].find("</title") else {
        return String::new();
    };
    let raw = &html[body_start..body_start + end];
    let text = decode_entities(raw);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Fetch a page quickly (short timeout, byte budget) and return its title,
/// final URL and query-relevant readable excerpt. `None` on any failure or
/// blocked/private host.
async fn fetch_raw(url: &str, timeout_ms: u64) -> Option<(String, String)> {
    let parsed = reqwest::Url::parse(url).ok()?;
    if !is_allowed_public_url(&parsed) {
        return None;
    }
    let client = secure_client_builder()
        .connect_timeout(std::time::Duration::from_millis(timeout_ms.clamp(500, 3000)))
        .timeout(std::time::Duration::from_millis(timeout_ms.clamp(800, 15000)))
        .redirect(safe_redirect_policy(4))
        .user_agent("Mozilla/5.0 (compatible; BegardAiFetcher/1.0)")
        .build()
        .ok()?;
    let resp = client.get(parsed).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    if let Some(ct) = resp.headers().get(reqwest::header::CONTENT_TYPE) {
        let ct = ct.to_str().unwrap_or("").to_lowercase();
        if !(ct.contains("text/html") || ct.contains("text/plain") || ct.contains("application/xhtml")) {
            return None;
        }
    }
    let final_url = resp.url().to_string();
    let mut buf: Vec<u8> = Vec::with_capacity(64 * 1024);
    let mut resp = resp;
    while let Ok(Some(chunk)) = resp.chunk().await {
        let take = (MAX_HTML_BYTES - buf.len()).min(chunk.len());
        buf.extend_from_slice(&chunk[..take]);
        if buf.len() >= MAX_HTML_BYTES {
            break;
        }
    }
    if buf.is_empty() {
        return None;
    }
    Some((final_url, String::from_utf8_lossy(&buf).into_owned()))
}

fn clean_page_text(raw: &str) -> Option<(String, String)> {
    let title = extract_title(raw);
    let text = html_to_text(raw);
    if text.chars().count() < 40 {
        return None;
    }
    if text.contains("@font-face")
        || text.contains("document.createElement")
        || text.contains("window.addEventListener")
    {
        return None;
    }
    Some((title, text))
}

/// Fetch a page quickly (short timeout, byte budget) and return its title,
/// final URL and query-relevant readable excerpt. `None` on any failure or
/// blocked/private host.
pub async fn fetch_page(
    url: &str,
    terms: &[String],
    timeout_ms: u64,
    max_chars: usize,
) -> Option<FetchedPage> {
    let (final_url, raw) = fetch_raw(url, timeout_ms).await?;
    let (title, text) = clean_page_text(&raw)?;
    let excerpt = best_excerpt(&text, terms, max_chars);
    if excerpt.chars().count() < 30 {
        None
    } else {
        Some(FetchedPage {
            url: final_url,
            title,
            text: excerpt,
        })
    }
}

/// Fetch a page and return the full extracted readable text (not just the
/// query-relevant excerpt), truncated to `max_chars` from the start. Used by
/// the AI agent's "select relevant sites from top 50 → read full pages"
/// pipeline so answers can rely on real, complete page content.
pub async fn fetch_page_full(url: &str, timeout_ms: u64, max_chars: usize) -> Option<FetchedPage> {
    let (final_url, raw) = fetch_raw(url, timeout_ms).await?;
    let (title, text) = clean_page_text(&raw)?;
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() < 40 {
        return None;
    }
    let mut out: String = clean.chars().take(max_chars.max(200)).collect();
    if clean.chars().count() > max_chars.max(200) {
        out.push('…');
    }
    Some(FetchedPage {
        url: final_url,
        title,
        text: out,
    })
}

/// Fetch a page quickly and return only the query-relevant excerpt.
pub async fn fetch_excerpt(
    url: &str,
    terms: &[String],
    timeout_ms: u64,
    max_chars: usize,
) -> Option<String> {
    fetch_page(url, terms, timeout_ms, max_chars)
        .await
        .map(|p| p.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_scripts_styles_and_nav_markup() {
        let html = "<html><head><title>x</title><style>.a{color:red}</style></head><body><!-- nav --><nav>Home About</nav><p>جاوااسکریپت یک زبان برنامه‌نویسی است.</p><script>alert(1)</script></body></html>";
        let text = html_to_text(html);
        assert!(text.contains("جاوااسکریپت"));
        assert!(!text.contains("alert"));
        assert!(!text.contains("color:red"));
        assert!(!text.contains("Home About"));
    }

    #[test]
    fn decodes_common_entities() {
        assert_eq!(html_to_text("<p>a&nbsp;b &amp; c &laquo;d&raquo; &#1605;</p>").trim(), "a b & c «d» م");
    }

    #[test]
    fn quoted_attributes_with_gt_do_not_leak_wiki_json() {
        let html = r#"<div data-mw='{"parts":[{"a":"x > y"}]}'><p>هوش مصنوعی شاخه‌ای از علوم رایانه است.</p></div>"#;
        let text = html_to_text(html);
        assert!(!text.contains("parts"), "{text}");
        assert!(text.contains("هوش مصنوعی"), "{text}");
    }

    #[test]
    fn wiki_site_notice_is_stripped_before_lead_sentence() {
        let text = "از ویکی‌پدیا، دانشنامهٔ آزاد پایتون (به انگلیسی : Python ) یک زبان برنامه‌نویسی تفسیری و سطح بالا است. پایتون در پروژه‌های هوش مصنوعی استفاده می‌شود.";
        let ex = best_excerpt(text, &["پایتون".into(), "چیست".into()], 300);
        assert!(ex.starts_with("پایتون"), "{ex}");
        assert!(ex.contains("زبان برنامه‌نویسی"), "{ex}");
        assert!(ex.contains("هوش مصنوعی"), "{ex}");
    }

    #[test]
    fn best_excerpt_keeps_query_sentences_in_order() {
        let text = "صفحه اصلی تماس با ما. این یک پاراگراف دربارهٔ موضوع دیگر است. جاوااسکریپت یک زبان برنامه‌نویسی پویا است که در مرورگرها اجرا می‌شود. جملهٔ بی‌ربط پایانی.";
        let terms = vec!["جاوا".to_string(), "اسکریپت".to_string()];
        let ex = best_excerpt(text, &terms, 260);
        assert!(ex.contains("جاوااسکریپت"), "{ex}");
        assert!(ex.contains("برنامه‌نویسی"), "{ex}");
        assert!(!ex.starts_with("صفحه اصلی"));
    }

    #[test]
    fn nav_like_lines_are_skipped() {
        let ex = best_excerpt("ورود ثبت نام منو. هوش مصنوعی شاخه‌ای از علوم رایانه است که به ساخت سامانه‌های هوشمند می‌پردازد.", &["هوش".into(), "مصنوعی".into()], 200);
        assert!(ex.contains("علوم رایانه"), "{ex}");
    }

    #[test]
    fn blocks_private_and_loopback_hosts() {
        assert!(is_blocked_host("localhost"));
        assert!(is_blocked_host("127.0.0.1"));
        assert!(is_blocked_host("10.0.0.5"));
        assert!(is_blocked_host("192.168.1.20"));
        assert!(is_blocked_host("172.16.0.9"));
        assert!(is_blocked_host("169.254.1.1"));
        assert!(is_blocked_host("::1"));
        assert!(is_blocked_host("printer.local"));
        assert!(!is_blocked_host("fa.wikipedia.org"));
        assert!(!is_blocked_host("8.8.8.8"));
    }

    #[test]
    fn blocks_normalized_and_mapped_private_hosts() {
        assert!(is_blocked_host(" localhost. "));
        assert!(is_blocked_host("[::1]."));
        assert!(is_blocked_host("foo.local."));
        assert!(is_blocked_ip("100.64.0.1".parse().unwrap()));
        assert!(is_blocked_ip("198.18.0.1".parse().unwrap()));
        assert!(is_blocked_ip("198.18.0.2".parse().unwrap()));
        assert!(is_blocked_ip("::ffff:127.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("fc00::1".parse().unwrap()));
        assert!(!is_blocked_ip("8.8.8.8".parse().unwrap()));
        // Fake-IP DNS pools outside the local VPN /30 must stay reachable.
        assert!(!is_blocked_ip("198.18.0.4".parse().unwrap()));
        assert!(!is_blocked_ip("198.18.0.19".parse().unwrap()));
        assert!(!is_blocked_ip("198.18.10.218".parse().unwrap()));
        assert!(!is_blocked_ip("198.19.1.1".parse().unwrap()));
    }

    #[test]
    fn url_policy_requires_public_http_without_credentials() {
        assert!(is_allowed_public_url_str("https://fa.wikipedia.org/wiki/پایتون"));
        assert!(is_allowed_public_url_str("http://example.com/path"));
        assert!(!is_allowed_public_url_str("http://localhost./"));
        assert!(!is_allowed_public_url_str("http://127.0.0.1/"));
        assert!(!is_allowed_public_url_str("http://2130706433/"));
        assert!(!is_allowed_public_url_str("http://[::ffff:127.0.0.1]/"));
        assert!(!is_allowed_public_url_str("http://user:pass@example.com/"));
        assert!(!is_allowed_public_url_str("file:///etc/passwd"));
        assert!(!is_allowed_public_url_str("not a url"));
    }

    #[test]
    fn extracts_clean_title() {
        let html = "<html><head><title> خبر &amp; گزارش | مثال </title></head><body>x</body></html>";
        assert_eq!(extract_title(html), "خبر & گزارش | مثال");
        assert_eq!(extract_title("<html></html>"), "");
    }
}
