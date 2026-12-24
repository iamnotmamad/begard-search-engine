//! Wave-500 sliding-window cross-site crawl scheduler.
//!
//! This is the crawler's "Sharded Wave-500" method for the Persian web:
//!
//! * **Distinct-site claim** — a wave claims one pending URL per site before
//!   touching a second URL from the same host, so 500 in-flight requests cover
//!   ~500 different websites instead of hammering a handful of big portals.
//! * **Sliding window** — the crawler keeps up to 500 requests in flight and
//!   immediately launches the next queued job whenever any request completes
//!   (no barrier / head-of-line blocking by slow hosts).
//! * **Page-by-page recursion** — each accepted page's same-host links are
//!   re-queued for the next wave, turning every discovered homepage into a
//!   deep page-by-page site crawl.
//!
//! The pure helpers here are unit-tested and reused by `server::auto_crawl_tick`.

use std::collections::{HashMap, VecDeque};

/// Canonical site key for a domain/host: lowercase and without a leading
/// `www.`. Subdomains stay separate sites (a journal subdomain is its own
/// host for concurrency/politeness).
pub fn site_key(domain: &str) -> String {
    let d = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    d.strip_prefix("www.").unwrap_or(&d).to_string()
}

/// Default number of simultaneous distinct-site lanes in a crawl wave.
pub const WAVE_LANES: usize = 500;

/// Reorder claimed queue items into round-robin site buckets so that the first
/// `lanes` slots contain as many distinct sites as possible. Items from the
/// same site are deferred to later rounds, preserving their relative order,
/// and nothing is dropped.
pub fn wave_order<T, F>(items: Vec<T>, site_of: F, lanes: usize) -> Vec<T>
where
    F: Fn(&T) -> String,
{
    let lanes = lanes.max(1);
    let mut order: Vec<String> = Vec::new();
    let mut buckets: HashMap<String, VecDeque<T>> = HashMap::new();
    for item in items {
        let key = site_of(&item);
        if !buckets.contains_key(&key) {
            order.push(key.clone());
        }
        buckets.entry(key).or_default().push_back(item);
    }

    let total: usize = buckets.values().map(|b| b.len()).sum();
    let mut out = Vec::with_capacity(total);
    // First emit one item from every site (maximizes distinct sites in the
    // initial `lanes` window), then emit second items, etc. If there are fewer
    // distinct sites than lanes, the extra rounds fill the window immediately.
    loop {
        let mut progressed = false;
        for key in &order {
            if let Some(bucket) = buckets.get_mut(key) {
                if let Some(item) = bucket.pop_front() {
                    out.push(item);
                    progressed = true;
                }
            }
        }
        if !progressed {
            break;
        }
        if out.len() >= total {
            break;
        }
    }
    let _ = lanes;
    out
}

/// Congestion-adaptive in-flight window for the Wave-500 dispatcher (AIMD).
///
/// The crawler still maintains 500 worker lanes and claims up to 500 distinct
/// sites per wave, but on constrained last-mile links / home routers launching
/// 500 TCP connects in the same millisecond collapses the success rate (most
/// connects time out and URLs burn through their retries). This controller
/// starts from a moderate window, gently ramps up on healthy completions
/// (toward the 500-lane ceiling) and backs off sharply whenever a connect
/// timeout signals congestion. On a healthy link it converges to 500 in
/// flight; on a constrained link it settles near the connection ceiling while
/// still targeting 500 distinct sites per wave.
#[derive(Debug, Clone)]
pub struct AdaptiveWindow {
    current: usize,
    min: usize,
    max: usize,
    successes: usize,
    ramp_every: usize,
    step: usize,
}

impl AdaptiveWindow {
    pub fn new(min: usize, max: usize, initial: usize) -> Self {
        let min = min.max(1);
        let max = max.max(min);
        let current = initial.clamp(min, max);
        Self {
            current,
            min,
            max,
            successes: 0,
            ramp_every: 8,
            step: 8,
        }
    }

    pub fn window(&self) -> usize {
        self.current
    }

    /// A fetch completed at the HTTP/TLS level (even if the page itself was
    /// later rejected as low-value): widen the window periodically.
    pub fn on_success(&mut self) {
        self.successes += 1;
        if self.successes >= self.ramp_every {
            self.successes = 0;
            self.current = (self.current + self.step).min(self.max);
        }
    }

    /// A connect/read timeout happened: treat as congestion and back off.
    pub fn on_timeout(&mut self) {
        self.successes = 0;
        let cut = (self.current / 4).max(2);
        self.current = self.current.saturating_sub(cut).max(self.min);
    }
}

/// Number of distinct sites present in a slice of site keys.
pub fn distinct_sites<I, S>(keys: I) -> usize
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut set = std::collections::HashSet::new();
    for k in keys {
        set.insert(site_key(k.as_ref()));
    }
    set.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_key_normalizes_www_case_and_dot() {
        assert_eq!(site_key("WWW.Example.IR."), "example.ir");
        assert_eq!(site_key("news.example.ir"), "news.example.ir");
        assert_eq!(site_key("www.www.example.com"), "www.example.com");
    }

    #[test]
    fn wave_order_puts_one_item_per_site_first_without_dropping_duplicates() {
        let items = vec![
            ("a", "a.ir"),
            ("a2", "a.ir"),
            ("a3", "a.ir"),
            ("b", "b.ir"),
            ("b2", "b.ir"),
            ("c", "c.ir"),
        ];
        let ordered = wave_order(items, |(_, d)| site_key(d), 3);
        assert_eq!(ordered.len(), 6);
        let first_three: Vec<&str> = ordered.iter().take(3).map(|x| x.0).collect();
        let distinct: std::collections::HashSet<String> = ordered
            .iter()
            .take(3)
            .map(|(_, d)| site_key(d))
            .collect();
        assert_eq!(distinct.len(), 3, "first window must be distinct sites: {first_three:?}");
        assert_eq!(ordered[0].0, "a");
        assert_eq!(ordered[1].0, "b");
        assert_eq!(ordered[2].0, "c");
        // Later rounds rotate across sites and preserve per-site order.
        assert_eq!(ordered[3].0, "a2");
        assert_eq!(ordered[4].0, "b2");
        assert_eq!(ordered[5].0, "a3");
    }

    #[test]
    fn wave_order_handles_fewer_sites_than_lanes() {
        let items = vec![("x1", "x.ir"), ("x2", "x.ir"), ("y1", "y.ir")];
        let ordered = wave_order(items, |(_, d)| site_key(d), 500);
        assert_eq!(ordered.len(), 3);
        assert_eq!(ordered[0].0, "x1");
        assert_eq!(ordered[1].0, "y1");
        assert_eq!(ordered[2].0, "x2");
        assert_eq!(distinct_sites(ordered.iter().map(|(_, d)| *d)), 2);
    }

    #[test]
    fn adaptive_window_ramps_on_success_and_backs_off_on_timeout() {
        let mut w = AdaptiveWindow::new(16, 500, 32);
        assert_eq!(w.window(), 32);
        // Eight successes widen by one step.
        for _ in 0..8 {
            w.on_success();
        }
        assert_eq!(w.window(), 40);
        // Timeouts shrink by a quarter but never below the floor.
        w.on_timeout();
        assert_eq!(w.window(), 30);
        for _ in 0..50 {
            w.on_timeout();
        }
        assert_eq!(w.window(), 16);
        // A healthy link ramps all the way to the 500-lane ceiling.
        let mut fast = AdaptiveWindow::new(16, 500, 32);
        for _ in 0..1000 {
            fast.on_success();
        }
        assert_eq!(fast.window(), 500);
    }
}
