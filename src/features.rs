//! Machine-readable registry of implemented Begard v2 features.
//! `/api/v1/features` exposes this list; `new_in_this_pass` marks the
//! crawler/link-intelligence/site-indexer/operator feature pack.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Feature {
    pub id: String,
    pub area: String,
    pub name: String,
    pub new_in_this_pass: bool,
}

pub fn all_features() -> Vec<Feature> {
    let mut out = Vec::new();
    out.push(Feature { id: "N001".into(), area: "A".into(), name: "Anchor-text extraction for every outbound link".into(), new_in_this_pass: true });
    out.push(Feature { id: "N002".into(), area: "A".into(), name: "rel attribute parsing on links (nofollow/sponsored/ugc)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N003".into(), area: "A".into(), name: "Navigational chrome detection for links inside nav/header/footer".into(), new_in_this_pass: true });
    out.push(Feature { id: "N004".into(), area: "A".into(), name: "Link title attribute capture".into(), new_in_this_pass: true });
    out.push(Feature { id: "N005".into(), area: "A".into(), name: "Order-preserving outbound link deduplication".into(), new_in_this_pass: true });
    out.push(Feature { id: "N006".into(), area: "A".into(), name: "RSS feed autodiscovery from link rel=alternate".into(), new_in_this_pass: true });
    out.push(Feature { id: "N007".into(), area: "A".into(), name: "Atom feed autodiscovery from link rel=alternate".into(), new_in_this_pass: true });
    out.push(Feature { id: "N008".into(), area: "A".into(), name: "Canonical URL extraction from link rel=canonical".into(), new_in_this_pass: true });
    out.push(Feature { id: "N009".into(), area: "A".into(), name: "Meta robots noindex detection".into(), new_in_this_pass: true });
    out.push(Feature { id: "N010".into(), area: "A".into(), name: "Meta robots nofollow detection".into(), new_in_this_pass: true });
    out.push(Feature { id: "N011".into(), area: "A".into(), name: "Googlebot/Bingbot robots meta recognition".into(), new_in_this_pass: true });
    out.push(Feature { id: "N012".into(), area: "A".into(), name: "X-Robots-Tag response header noindex enforcement".into(), new_in_this_pass: true });
    out.push(Feature { id: "N013".into(), area: "A".into(), name: "JSON-LD URL mining (article/item/breadcrumb URLs)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N014".into(), area: "A".into(), name: "og:title fallback when title is empty".into(), new_in_this_pass: true });
    out.push(Feature { id: "N015".into(), area: "A".into(), name: "twitter:title fallback for titles".into(), new_in_this_pass: true });
    out.push(Feature { id: "N016".into(), area: "A".into(), name: "og:description fallback for meta descriptions".into(), new_in_this_pass: true });
    out.push(Feature { id: "N017".into(), area: "A".into(), name: "twitter:description fallback for meta descriptions".into(), new_in_this_pass: true });
    out.push(Feature { id: "N018".into(), area: "A".into(), name: "pubdate/dc.date/itemprop datePublished/og:published_time extraction".into(), new_in_this_pass: true });
    out.push(Feature { id: "N019".into(), area: "A".into(), name: "article:modified_time and og:updated_time fallback dates".into(), new_in_this_pass: true });
    out.push(Feature { id: "N020".into(), area: "A".into(), name: "time[datetime] publication date extraction".into(), new_in_this_pass: true });
    out.push(Feature { id: "N021".into(), area: "A".into(), name: "h4 heading extraction for deeper section context".into(), new_in_this_pass: true });
    out.push(Feature { id: "N022".into(), area: "A".into(), name: "role=main main-content container recognition".into(), new_in_this_pass: true });
    out.push(Feature { id: "N023".into(), area: "A".into(), name: "Language detection using title + headings + body combined".into(), new_in_this_pass: true });
    out.push(Feature { id: "N024".into(), area: "A".into(), name: "xhtml content-type acceptance alongside text/html".into(), new_in_this_pass: true });
    out.push(Feature { id: "N025".into(), area: "A".into(), name: "HTTP non-2xx status rejection with status code detail".into(), new_in_this_pass: true });
    out.push(Feature { id: "N026".into(), area: "A".into(), name: "HTTP 429/503 rate-limit detection with Retry-After detail".into(), new_in_this_pass: true });
    out.push(Feature { id: "N027".into(), area: "A".into(), name: "Same-host canonical URL collapse to avoid duplicate docs".into(), new_in_this_pass: true });
    out.push(Feature { id: "N028".into(), area: "A".into(), name: "Response final-URL vs canonical URL tracking in fetch result".into(), new_in_this_pass: true });
    out.push(Feature { id: "N029".into(), area: "A".into(), name: "Fetched-page content hash exposure for adaptive recrawl".into(), new_in_this_pass: true });
    out.push(Feature { id: "N030".into(), area: "A".into(), name: "JSON-LD URL merging into discovered link list".into(), new_in_this_pass: true });
    out.push(Feature { id: "N031".into(), area: "R".into(), name: "robots.txt user-agent group parser".into(), new_in_this_pass: true });
    out.push(Feature { id: "N032".into(), area: "R".into(), name: "robots.txt specific-agent precedence over wildcard".into(), new_in_this_pass: true });
    out.push(Feature { id: "N033".into(), area: "R".into(), name: "robots.txt Allow directive support".into(), new_in_this_pass: true });
    out.push(Feature { id: "N034".into(), area: "R".into(), name: "robots.txt longest-match precedence".into(), new_in_this_pass: true });
    out.push(Feature { id: "N035".into(), area: "R".into(), name: "robots.txt Allow-wins-tie semantics".into(), new_in_this_pass: true });
    out.push(Feature { id: "N036".into(), area: "R".into(), name: "robots.txt wildcard * pattern matching".into(), new_in_this_pass: true });
    out.push(Feature { id: "N037".into(), area: "R".into(), name: "robots.txt end-anchor pattern matching".into(), new_in_this_pass: true });
    out.push(Feature { id: "N038".into(), area: "R".into(), name: "robots.txt Crawl-delay parsing in milliseconds".into(), new_in_this_pass: true });
    out.push(Feature { id: "N039".into(), area: "R".into(), name: "robots.txt Request-rate parsing".into(), new_in_this_pass: true });
    out.push(Feature { id: "N040".into(), area: "R".into(), name: "robots.txt Sitemap declaration collection".into(), new_in_this_pass: true });
    out.push(Feature { id: "N041".into(), area: "R".into(), name: "robots.txt multi-group merging for same agent".into(), new_in_this_pass: true });
    out.push(Feature { id: "N042".into(), area: "R".into(), name: "robots.txt 512 KiB parse-budget cap".into(), new_in_this_pass: true });
    out.push(Feature { id: "N043".into(), area: "R".into(), name: "robots.txt 10-minute in-memory TTL cache".into(), new_in_this_pass: true });
    out.push(Feature { id: "N044".into(), area: "R".into(), name: "robots.txt cache host-cap eviction at 2048 origins".into(), new_in_this_pass: true });
    out.push(Feature { id: "N045".into(), area: "R".into(), name: "Crawl-site delay raised to robots Crawl-delay (max 10s)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N046".into(), area: "U".into(), name: "Tracking parameter classifier (utm/fbclid/gclid/msclkid/etc.)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N047".into(), area: "U".into(), name: "Extended tracking params (ref_url/campaign/igshid/spm/_ga)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N048".into(), area: "U".into(), name: "Query trap: replytocom comment loops".into(), new_in_this_pass: true });
    out.push(Feature { id: "N049".into(), area: "U".into(), name: "Query trap: session-id parameters (phpsessid/sid/jsessionid)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N050".into(), area: "U".into(), name: "Query trap: share/print/amp output variants".into(), new_in_this_pass: true });
    out.push(Feature { id: "N051".into(), area: "U".into(), name: "Query trap: cart actions and WC-AJAX".into(), new_in_this_pass: true });
    out.push(Feature { id: "N052".into(), area: "U".into(), name: "Query trap: deep pagination beyond page 100".into(), new_in_this_pass: true });
    out.push(Feature { id: "N053".into(), area: "U".into(), name: "Query trap: sort/orderby/filter/view layout variants".into(), new_in_this_pass: true });
    out.push(Feature { id: "N054".into(), area: "U".into(), name: "Utility path filter: tag/tags archives".into(), new_in_this_pass: true });
    out.push(Feature { id: "N055".into(), area: "U".into(), name: "Utility path filter: category/categories archives".into(), new_in_this_pass: true });
    out.push(Feature { id: "N056".into(), area: "U".into(), name: "Utility path filter: author/authors archives".into(), new_in_this_pass: true });
    out.push(Feature { id: "N057".into(), area: "U".into(), name: "Utility path filter: search results/login/signup/account".into(), new_in_this_pass: true });
    out.push(Feature { id: "N058".into(), area: "U".into(), name: "Utility path filter: wp-admin/wp-login/wp-json/xmlrpc".into(), new_in_this_pass: true });
    out.push(Feature { id: "N059".into(), area: "U".into(), name: "Utility path filter: feed/rss/atom endpoints".into(), new_in_this_pass: true });
    out.push(Feature { id: "N060".into(), area: "U".into(), name: "Utility path filter: cart/checkout/profile".into(), new_in_this_pass: true });
    out.push(Feature { id: "N061".into(), area: "U".into(), name: "Utility path filter: cdn-cgi/wp-content/wp-includes".into(), new_in_this_pass: true });
    out.push(Feature { id: "N062".into(), area: "U".into(), name: "Asset extension filter (20+ image/font/archive/media/doc types)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N063".into(), area: "U".into(), name: "URL length trap detection (>600 chars)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N064".into(), area: "U".into(), name: "URL path-depth trap detection (>18 segments)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N065".into(), area: "U".into(), name: "Repeating path-segment n-gram trap detection".into(), new_in_this_pass: true });
    out.push(Feature { id: "N066".into(), area: "U".into(), name: "Duplicate path n-gram trap detection".into(), new_in_this_pass: true });
    out.push(Feature { id: "N067".into(), area: "U".into(), name: "Numeric ID chain trap detection".into(), new_in_this_pass: true });
    out.push(Feature { id: "N068".into(), area: "U".into(), name: "Double-slash path trap detection".into(), new_in_this_pass: true });
    out.push(Feature { id: "N069".into(), area: "U".into(), name: "Canonical URL duplicate-slash collapsing".into(), new_in_this_pass: true });
    out.push(Feature { id: "N070".into(), area: "U".into(), name: "Canonical URL query sort + dedup normalization".into(), new_in_this_pass: true });
    out.push(Feature { id: "N071".into(), area: "U".into(), name: "Canonical URL tracking parameter stripping".into(), new_in_this_pass: true });
    out.push(Feature { id: "N072".into(), area: "U".into(), name: "Canonical URL fragment removal".into(), new_in_this_pass: true });
    out.push(Feature { id: "N073".into(), area: "U".into(), name: "Canonical URL lowercase host and www stripping".into(), new_in_this_pass: true });
    out.push(Feature { id: "N074".into(), area: "U".into(), name: "Path depth computation helper".into(), new_in_this_pass: true });
    out.push(Feature { id: "N075".into(), area: "U".into(), name: "Article-like URL classifier (slug/date/numeric id)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N076".into(), area: "U".into(), name: "Section-hub URL classifier".into(), new_in_this_pass: true });
    out.push(Feature { id: "N077".into(), area: "U".into(), name: "Anchor-text content-word scoring (Persian + English)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N078".into(), area: "U".into(), name: "Anchor length quality scoring".into(), new_in_this_pass: true });
    out.push(Feature { id: "N079".into(), area: "U".into(), name: "Link score internal vs external target weighting".into(), new_in_this_pass: true });
    out.push(Feature { id: "N080".into(), area: "U".into(), name: "Link score depth/article/section weighting".into(), new_in_this_pass: true });
    out.push(Feature { id: "N081".into(), area: "U".into(), name: "Link score date-in-path freshness boost".into(), new_in_this_pass: true });
    out.push(Feature { id: "N082".into(), area: "U".into(), name: "Link score nofollow/sponsored/ugc penalty".into(), new_in_this_pass: true });
    out.push(Feature { id: "N083".into(), area: "U".into(), name: "Link score nav-chrome penalty".into(), new_in_this_pass: true });
    out.push(Feature { id: "N084".into(), area: "U".into(), name: "Link score query-string duplicate-risk penalty".into(), new_in_this_pass: true });
    out.push(Feature { id: "N085".into(), area: "U".into(), name: "Link score stable after tracking-param normalization".into(), new_in_this_pass: true });
    out.push(Feature { id: "N086".into(), area: "S".into(), name: "Feed candidate merge (advertised + well-known paths)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N087".into(), area: "S".into(), name: "Feed candidate cap (16 per site)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N088".into(), area: "S".into(), name: "RSS 2.0 item link parsing".into(), new_in_this_pass: true });
    out.push(Feature { id: "N089".into(), area: "S".into(), name: "Atom entry alternate link parsing".into(), new_in_this_pass: true });
    out.push(Feature { id: "N090".into(), area: "S".into(), name: "Atom enclosure/media link exclusion".into(), new_in_this_pass: true });
    out.push(Feature { id: "N091".into(), area: "S".into(), name: "Feed XML entity decoding".into(), new_in_this_pass: true });
    out.push(Feature { id: "N092".into(), area: "S".into(), name: "Feed relative URL resolution".into(), new_in_this_pass: true });
    out.push(Feature { id: "N093".into(), area: "S".into(), name: "Sitemap entry loc parsing".into(), new_in_this_pass: true });
    out.push(Feature { id: "N094".into(), area: "S".into(), name: "Sitemap lastmod parsing".into(), new_in_this_pass: true });
    out.push(Feature { id: "N095".into(), area: "S".into(), name: "Sitemap priority parsing".into(), new_in_this_pass: true });
    out.push(Feature { id: "N096".into(), area: "S".into(), name: "Sitemap changefreq parsing".into(), new_in_this_pass: true });
    out.push(Feature { id: "N097".into(), area: "S".into(), name: "Sitemap index child discovery".into(), new_in_this_pass: true });
    out.push(Feature { id: "N098".into(), area: "S".into(), name: "Sitemap entry ranking by priority/article/lastmod".into(), new_in_this_pass: true });
    out.push(Feature { id: "N099".into(), area: "S".into(), name: "Recursive sitemap index BFS fetch".into(), new_in_this_pass: true });
    out.push(Feature { id: "N100".into(), area: "S".into(), name: "Robots-declared + well-known sitemap merge".into(), new_in_this_pass: true });
    out.push(Feature { id: "N101".into(), area: "S".into(), name: "Sitemap child same-host filtering".into(), new_in_this_pass: true });
    out.push(Feature { id: "N102".into(), area: "S".into(), name: "Sitemap file budget limiting".into(), new_in_this_pass: true });
    out.push(Feature { id: "N103".into(), area: "S".into(), name: "Sitemap URL utility/asset/trap filtering".into(), new_in_this_pass: true });
    out.push(Feature { id: "N104".into(), area: "S".into(), name: "Sitemap duplicate loc removal".into(), new_in_this_pass: true });
    out.push(Feature { id: "N105".into(), area: "S".into(), name: "Sitemap HTTP error tolerance (continue on failure)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N106".into(), area: "S".into(), name: "Feed HTTP error tolerance (continue on failure)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N107".into(), area: "S".into(), name: "Feed same-host article filtering".into(), new_in_this_pass: true });
    out.push(Feature { id: "N108".into(), area: "S".into(), name: "Feed URL canonicalization".into(), new_in_this_pass: true });
    out.push(Feature { id: "N109".into(), area: "S".into(), name: "Crawl-site sitemap seeding with 400 URL budget".into(), new_in_this_pass: true });
    out.push(Feature { id: "N110".into(), area: "S".into(), name: "Deep indexer sitemap seeding with 800 URL budget".into(), new_in_this_pass: true });
    out.push(Feature { id: "N111".into(), area: "D".into(), name: "64-bit FNV-1a content fingerprint".into(), new_in_this_pass: true });
    out.push(Feature { id: "N112".into(), area: "D".into(), name: "Whitespace-normalized content hash".into(), new_in_this_pass: true });
    out.push(Feature { id: "N113".into(), area: "D".into(), name: "4-word shingle extraction for short pages".into(), new_in_this_pass: true });
    out.push(Feature { id: "N114".into(), area: "D".into(), name: "64-bit SimHash over shingle stream".into(), new_in_this_pass: true });
    out.push(Feature { id: "N115".into(), area: "D".into(), name: "Hamming-distance fingerprint comparison".into(), new_in_this_pass: true });
    out.push(Feature { id: "N116".into(), area: "D".into(), name: "Shingle Jaccard similarity calculation".into(), new_in_this_pass: true });
    out.push(Feature { id: "N117".into(), area: "D".into(), name: "Combined near-duplicate detector (SimHash OR Jaccard)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N118".into(), area: "D".into(), name: "Near-duplicate content skip in crawl_site".into(), new_in_this_pass: true });
    out.push(Feature { id: "N119".into(), area: "D".into(), name: "Near-duplicate content skip in deep indexer".into(), new_in_this_pass: true });
    out.push(Feature { id: "N120".into(), area: "D".into(), name: "Near-duplicate skip counter in deep-crawl log".into(), new_in_this_pass: true });
    out.push(Feature { id: "N121".into(), area: "T".into(), name: "SQLite http_cache table".into(), new_in_this_pass: true });
    out.push(Feature { id: "N122".into(), area: "T".into(), name: "SQLite crawl_seen ledger table".into(), new_in_this_pass: true });
    out.push(Feature { id: "N123".into(), area: "T".into(), name: "HTTP cache entry read API".into(), new_in_this_pass: true });
    out.push(Feature { id: "N124".into(), area: "T".into(), name: "HTTP cache entry write API".into(), new_in_this_pass: true });
    out.push(Feature { id: "N125".into(), area: "T".into(), name: "Change counter persisted per URL".into(), new_in_this_pass: true });
    out.push(Feature { id: "N126".into(), area: "T".into(), name: "Adaptive recrawl backoff schedule (up to 7 days)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N127".into(), area: "T".into(), name: "Due-recrawl query ordered by change count".into(), new_in_this_pass: true });
    out.push(Feature { id: "N128".into(), area: "T".into(), name: "Seen-URL mark API with first/last seen timestamps".into(), new_in_this_pass: true });
    out.push(Feature { id: "N129".into(), area: "T".into(), name: "Seen-URL repeat detection API".into(), new_in_this_pass: true });
    out.push(Feature { id: "N130".into(), area: "T".into(), name: "Seen-URL count query".into(), new_in_this_pass: true });
    out.push(Feature { id: "N131".into(), area: "T".into(), name: "Frontier queue listing by status".into(), new_in_this_pass: true });
    out.push(Feature { id: "N132".into(), area: "T".into(), name: "Frontier failed-row retry with priority decay".into(), new_in_this_pass: true });
    out.push(Feature { id: "N133".into(), area: "T".into(), name: "Frontier status-based clearing API".into(), new_in_this_pass: true });
    out.push(Feature { id: "N134".into(), area: "T".into(), name: "WAL recovery resets interrupted rows to pending".into(), new_in_this_pass: true });
    out.push(Feature { id: "N135".into(), area: "T".into(), name: "Busy timeout + NORMAL synchronous pragmas kept".into(), new_in_this_pass: true });
    out.push(Feature { id: "N136".into(), area: "T".into(), name: "Queue source filter claim retained".into(), new_in_this_pass: true });
    out.push(Feature { id: "N137".into(), area: "C".into(), name: "order_links_meta scored link ordering".into(), new_in_this_pass: true });
    out.push(Feature { id: "N138".into(), area: "C".into(), name: "Backward-compatible order_links URL wrapper".into(), new_in_this_pass: true });
    out.push(Feature { id: "N139".into(), area: "C".into(), name: "Per-bucket score sorting for frontier order".into(), new_in_this_pass: true });
    out.push(Feature { id: "N140".into(), area: "C".into(), name: "Max links per page frontier breadth cap".into(), new_in_this_pass: true });
    out.push(Feature { id: "N141".into(), area: "C".into(), name: "Respect-nofollow optional crawl switch".into(), new_in_this_pass: true });
    out.push(Feature { id: "N142".into(), area: "C".into(), name: "Feed seeding during normal crawl_site".into(), new_in_this_pass: true });
    out.push(Feature { id: "N143".into(), area: "C".into(), name: "Canonical visited-key dedup in crawl_site".into(), new_in_this_pass: true });
    out.push(Feature { id: "N144".into(), area: "C".into(), name: "Final-URL duplicate skip in crawl_site".into(), new_in_this_pass: true });
    out.push(Feature { id: "N145".into(), area: "C".into(), name: "Per-origin robots crawl-delay in crawl_site".into(), new_in_this_pass: true });
    out.push(Feature { id: "N146".into(), area: "C".into(), name: "Priority-heap deep site crawler".into(), new_in_this_pass: true });
    out.push(Feature { id: "N147".into(), area: "C".into(), name: "Deep crawler meta+feeds+sitemap unified frontier".into(), new_in_this_pass: true });
    out.push(Feature { id: "N148".into(), area: "C".into(), name: "Deep crawler per-section page budget".into(), new_in_this_pass: true });
    out.push(Feature { id: "N149".into(), area: "C".into(), name: "Deep crawler near-duplicate suppression".into(), new_in_this_pass: true });
    out.push(Feature { id: "N150".into(), area: "C".into(), name: "Deep crawler seen-URL expansion mode".into(), new_in_this_pass: true });
    out.push(Feature { id: "N151".into(), area: "C".into(), name: "Deep crawler canonical final URL dedup".into(), new_in_this_pass: true });
    out.push(Feature { id: "N152".into(), area: "C".into(), name: "Deep crawler deterministic score+URL tie-break".into(), new_in_this_pass: true });
    out.push(Feature { id: "N153".into(), area: "C".into(), name: "Internal-link miner article-like bonus".into(), new_in_this_pass: true });
    out.push(Feature { id: "N154".into(), area: "C".into(), name: "Internal-link miner section-hub bonus".into(), new_in_this_pass: true });
    out.push(Feature { id: "N155".into(), area: "C".into(), name: "Internal-link miner pagination penalty".into(), new_in_this_pass: true });
    out.push(Feature { id: "N156".into(), area: "C".into(), name: "Internal-link miner utility/trap/asset filtering".into(), new_in_this_pass: true });
    out.push(Feature { id: "N157".into(), area: "C".into(), name: "Candidate-host utility/trap/asset filtering".into(), new_in_this_pass: true });
    out.push(Feature { id: "N158".into(), area: "C".into(), name: "Candidate-host query-string exclusion retained".into(), new_in_this_pass: true });
    out.push(Feature { id: "N159".into(), area: "C".into(), name: "Sitemap fetch wrapper with configurable max files".into(), new_in_this_pass: true });
    out.push(Feature { id: "N160".into(), area: "C".into(), name: "Robots rules passed to sitemap discovery".into(), new_in_this_pass: true });
    out.push(Feature { id: "N161".into(), area: "P".into(), name: "POST /api/v1/index-site deep-index endpoint".into(), new_in_this_pass: true });
    out.push(Feature { id: "N162".into(), area: "P".into(), name: "GET /api/v1/site site pages listing endpoint".into(), new_in_this_pass: true });
    out.push(Feature { id: "N163".into(), area: "P".into(), name: "GET /api/v1/site section coverage aggregation".into(), new_in_this_pass: true });
    out.push(Feature { id: "N164".into(), area: "P".into(), name: "GET /api/v1/site language distribution aggregation".into(), new_in_this_pass: true });
    out.push(Feature { id: "N165".into(), area: "P".into(), name: "GET /api/v1/site latest publication timestamp".into(), new_in_this_pass: true });
    out.push(Feature { id: "N166".into(), area: "P".into(), name: "GET /api/v1/frontier queue inspection endpoint".into(), new_in_this_pass: true });
    out.push(Feature { id: "N167".into(), area: "P".into(), name: "POST /api/v1/frontier/retry failed requeue endpoint".into(), new_in_this_pass: true });
    out.push(Feature { id: "N168".into(), area: "P".into(), name: "GET /api/v1/link-score policy debug endpoint".into(), new_in_this_pass: true });
    out.push(Feature { id: "N169".into(), area: "P".into(), name: "GET /api/v1/robots parser inspection endpoint".into(), new_in_this_pass: true });
    out.push(Feature { id: "N170".into(), area: "P".into(), name: "GET /api/v1/features feature catalog endpoint".into(), new_in_this_pass: true });
    out.push(Feature { id: "N171".into(), area: "P".into(), name: "GET /sitemap.xml self-hosted indexed URL sitemap".into(), new_in_this_pass: true });
    out.push(Feature { id: "N172".into(), area: "P".into(), name: "GET /robots.txt self-hosted crawler policy".into(), new_in_this_pass: true });
    out.push(Feature { id: "N173".into(), area: "P".into(), name: "CLI begard index-site deep indexing command".into(), new_in_this_pass: true });
    out.push(Feature { id: "N174".into(), area: "P".into(), name: "CLI index-site --max-pages flag".into(), new_in_this_pass: true });
    out.push(Feature { id: "N175".into(), area: "P".into(), name: "CLI index-site --depth flag".into(), new_in_this_pass: true });
    out.push(Feature { id: "N176".into(), area: "P".into(), name: "CLI index-site --delay-ms flag".into(), new_in_this_pass: true });
    out.push(Feature { id: "N177".into(), area: "P".into(), name: "CLI index-site --max-sitemaps flag".into(), new_in_this_pass: true });
    out.push(Feature { id: "N178".into(), area: "P".into(), name: "CLI index-site --max-per-section flag".into(), new_in_this_pass: true });
    out.push(Feature { id: "N179".into(), area: "P".into(), name: "CLI index-site --no-sitemap flag".into(), new_in_this_pass: true });
    out.push(Feature { id: "N180".into(), area: "P".into(), name: "CLI index-site --no-feeds flag".into(), new_in_this_pass: true });
    out.push(Feature { id: "N181".into(), area: "P".into(), name: "CLI index-site --respect-nofollow flag".into(), new_in_this_pass: true });
    out.push(Feature { id: "N182".into(), area: "P".into(), name: "CLI index-site --max-links flag".into(), new_in_this_pass: true });
    out.push(Feature { id: "N183".into(), area: "P".into(), name: "CLI index-site upsert existing URLs preserving ids".into(), new_in_this_pass: true });
    out.push(Feature { id: "N184".into(), area: "P".into(), name: "CLI begard frontier queue inspection command".into(), new_in_this_pass: true });
    out.push(Feature { id: "N185".into(), area: "P".into(), name: "CLI frontier --status filter".into(), new_in_this_pass: true });
    out.push(Feature { id: "N186".into(), area: "P".into(), name: "CLI frontier --limit flag".into(), new_in_this_pass: true });
    out.push(Feature { id: "N187".into(), area: "P".into(), name: "CLI frontier --retry-failed flag".into(), new_in_this_pass: true });
    out.push(Feature { id: "N188".into(), area: "P".into(), name: "CLI crawl-site --max-sitemaps/--no-feeds flags".into(), new_in_this_pass: true });
    out.push(Feature { id: "N189".into(), area: "P".into(), name: "CLI crawl-site --max-links/--max-per-section flags".into(), new_in_this_pass: true });
    out.push(Feature { id: "N190".into(), area: "P".into(), name: "CLI crawl-site --respect-nofollow flag".into(), new_in_this_pass: true });
    out.push(Feature { id: "N191".into(), area: "P".into(), name: "Index-site API upsert by canonical URL".into(), new_in_this_pass: true });
    out.push(Feature { id: "N192".into(), area: "P".into(), name: "Index-site API page list in JSON response".into(), new_in_this_pass: true });
    out.push(Feature { id: "N193".into(), area: "P".into(), name: "Index-site API input validation for HTTP(S) URLs".into(), new_in_this_pass: true });
    out.push(Feature { id: "N194".into(), area: "P".into(), name: "Index-site API bounded page/depth/delay limits".into(), new_in_this_pass: true });
    out.push(Feature { id: "N195".into(), area: "Q".into(), name: "site: matches subdomains as well as exact host".into(), new_in_this_pass: true });
    out.push(Feature { id: "N196".into(), area: "Q".into(), name: "-site: domain exclusion operator".into(), new_in_this_pass: true });
    out.push(Feature { id: "N197".into(), area: "Q".into(), name: "domain: alias for site:".into(), new_in_this_pass: true });
    out.push(Feature { id: "N198".into(), area: "Q".into(), name: "host: alias for site:".into(), new_in_this_pass: true });
    out.push(Feature { id: "N199".into(), area: "Q".into(), name: "title: alias for intitle:".into(), new_in_this_pass: true });
    out.push(Feature { id: "N200".into(), area: "Q".into(), name: "inurl: URL substring filter (multiple allowed)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N201".into(), area: "Q".into(), name: "filetype: URL extension filter".into(), new_in_this_pass: true });
    out.push(Feature { id: "N202".into(), area: "Q".into(), name: "ext: alias for filetype:".into(), new_in_this_pass: true });
    out.push(Feature { id: "N203".into(), area: "Q".into(), name: "lang: language filter".into(), new_in_this_pass: true });
    out.push(Feature { id: "N204".into(), area: "Q".into(), name: "before: publication date upper bound".into(), new_in_this_pass: true });
    out.push(Feature { id: "N205".into(), area: "Q".into(), name: "until: alias for before:".into(), new_in_this_pass: true });
    out.push(Feature { id: "N206".into(), area: "Q".into(), name: "after: publication date lower bound".into(), new_in_this_pass: true });
    out.push(Feature { id: "N207".into(), area: "Q".into(), name: "since: alias for after:".into(), new_in_this_pass: true });
    out.push(Feature { id: "N208".into(), area: "Q".into(), name: "Persian/Arabic digit normalization inside date operators".into(), new_in_this_pass: true });
    out.push(Feature { id: "N209".into(), area: "Q".into(), name: "URL extension helper for filetype operator".into(), new_in_this_pass: true });
    out.push(Feature { id: "N210".into(), area: "Q".into(), name: "Subdomain-aware host matching helper".into(), new_in_this_pass: true });
    out.push(Feature { id: "N211".into(), area: "Q".into(), name: "Document query-filter helper shared by filters".into(), new_in_this_pass: true });
    out.push(Feature { id: "N212".into(), area: "Q".into(), name: "inurl/filetype/lang/date operator tokens excluded from scoring".into(), new_in_this_pass: true });
    out.push(Feature { id: "N213".into(), area: "Q".into(), name: "-site: exclusion respects subdomains".into(), new_in_this_pass: true });
    out.push(Feature { id: "N214".into(), area: "Q".into(), name: "Before/after date filters exclude undated docs deterministically".into(), new_in_this_pass: true });
    out.push(Feature { id: "N215".into(), area: "Q".into(), name: "Bare site: query lists domain docs with new filters".into(), new_in_this_pass: true });
    out.push(Feature { id: "N216".into(), area: "Q".into(), name: "Filters compose with phrase/intitle/exclusion operators".into(), new_in_this_pass: true });
    out.push(Feature { id: "N217".into(), area: "Q".into(), name: "Multi-term query filters applied in scoring/passage/semantic passes".into(), new_in_this_pass: true });
    out.push(Feature { id: "N218".into(), area: "Q".into(), name: "Host filter applied in ranked-OR fallback paths".into(), new_in_this_pass: true });
    out.push(Feature { id: "N219".into(), area: "Q".into(), name: "Case-insensitive language prefix matching".into(), new_in_this_pass: true });
    out.push(Feature { id: "E001".into(), area: "E".into(), name: "BM25F field-weighted search".into(), new_in_this_pass: false });
    out.push(Feature { id: "E002".into(), area: "E".into(), name: "Persian ZWNJ dual-token indexing".into(), new_in_this_pass: false });
    out.push(Feature { id: "E003".into(), area: "E".into(), name: "NFKC/Arabic Presentation Forms normalization".into(), new_in_this_pass: false });
    out.push(Feature { id: "E004".into(), area: "E".into(), name: "Persian/Arabic digit folding".into(), new_in_this_pass: false });
    out.push(Feature { id: "E005".into(), area: "E".into(), name: "Light Persian/English stemming".into(), new_in_this_pass: false });
    out.push(Feature { id: "E006".into(), area: "E".into(), name: "Exact phrase operator".into(), new_in_this_pass: false });
    out.push(Feature { id: "E007".into(), area: "E".into(), name: "-term exclusion".into(), new_in_this_pass: false });
    out.push(Feature { id: "E008".into(), area: "E".into(), name: "intitle: operator".into(), new_in_this_pass: false });
    out.push(Feature { id: "E009".into(), area: "E".into(), name: "site: operator".into(), new_in_this_pass: false });
    out.push(Feature { id: "E010".into(), area: "E".into(), name: "Semantic char n-gram cosine layer".into(), new_in_this_pass: false });
    out.push(Feature { id: "E011".into(), area: "E".into(), name: "Curated synonym/expansion score boost".into(), new_in_this_pass: false });
    out.push(Feature { id: "E012".into(), area: "E".into(), name: "Learned word-network soft expansions".into(), new_in_this_pass: false });
    out.push(Feature { id: "E013".into(), area: "E".into(), name: "Title-coverage bonus".into(), new_in_this_pass: false });
    out.push(Feature { id: "E014".into(), area: "E".into(), name: "Exact-title phrase premium".into(), new_in_this_pass: false });
    out.push(Feature { id: "E015".into(), area: "E".into(), name: "Term-proximity passage bonus".into(), new_in_this_pass: false });
    out.push(Feature { id: "E016".into(), area: "E".into(), name: "Document quality prior".into(), new_in_this_pass: false });
    out.push(Feature { id: "E017".into(), area: "E".into(), name: "News freshness intent boost".into(), new_in_this_pass: false });
    out.push(Feature { id: "E018".into(), area: "E".into(), name: "Host-label navigational matching".into(), new_in_this_pass: false });
    out.push(Feature { id: "E019".into(), area: "E".into(), name: "Domain in-link authority tie-breaker".into(), new_in_this_pass: false });
    out.push(Feature { id: "E020".into(), area: "E".into(), name: "Domain diversity result cap".into(), new_in_this_pass: false });
    out.push(Feature { id: "E021".into(), area: "E".into(), name: "Google-style sitelinks eligibility".into(), new_in_this_pass: false });
    out.push(Feature { id: "E022".into(), area: "E".into(), name: "Single sitelink result per page".into(), new_in_this_pass: false });
    out.push(Feature { id: "E023".into(), area: "E".into(), name: "Did-you-mean spell correction".into(), new_in_this_pass: false });
    out.push(Feature { id: "E024".into(), area: "E".into(), name: "Title-phrase prefix suggestions".into(), new_in_this_pass: false });
    out.push(Feature { id: "E025".into(), area: "E".into(), name: "OpenSearch suggestion endpoint".into(), new_in_this_pass: false });
    out.push(Feature { id: "E026".into(), area: "E".into(), name: "Related searches chips".into(), new_in_this_pass: false });
    out.push(Feature { id: "E027".into(), area: "E".into(), name: "Real favicon proxy with cached icons".into(), new_in_this_pass: false });
    out.push(Feature { id: "E028".into(), area: "E".into(), name: "Dual SQLite store (docs/vocab/queue/search log)".into(), new_in_this_pass: false });
    out.push(Feature { id: "E029".into(), area: "E".into(), name: "Atomic docs.json persistence + hot reload".into(), new_in_this_pass: false });
    out.push(Feature { id: "E030".into(), area: "E".into(), name: "24/7 background light crawler".into(), new_in_this_pass: false });
    out.push(Feature { id: "E031".into(), area: "E".into(), name: "Frontier hysteresis lanes".into(), new_in_this_pass: false });
    out.push(Feature { id: "E032".into(), area: "E".into(), name: "Rotational known-page recrawl".into(), new_in_this_pass: false });
    out.push(Feature { id: "E033".into(), area: "E".into(), name: "Robots.txt respect on every fetch".into(), new_in_this_pass: false });
    out.push(Feature { id: "E034".into(), area: "E".into(), name: "Sitemap discovery (baseline)".into(), new_in_this_pass: false });
    out.push(Feature { id: "E035".into(), area: "E".into(), name: "Bulk concurrent seed crawling".into(), new_in_this_pass: false });
    out.push(Feature { id: "E036".into(), area: "E".into(), name: "New-site discovery from outlinks".into(), new_in_this_pass: false });
    out.push(Feature { id: "E037".into(), area: "E".into(), name: "URL canonicalization (baseline)".into(), new_in_this_pass: false });
    out.push(Feature { id: "E038".into(), area: "E".into(), name: "WAL SQLite mode with busy timeout".into(), new_in_this_pass: false });
    out.push(Feature { id: "E039".into(), area: "E".into(), name: "v3 windowed learned word associations".into(), new_in_this_pass: false });
    out.push(Feature { id: "E040".into(), area: "E".into(), name: "Registrable-domain association dedup".into(), new_in_this_pass: false });
    out.push(Feature { id: "E041".into(), area: "E".into(), name: "Multilingual noise-token filtering".into(), new_in_this_pass: false });
    out.push(Feature { id: "E042".into(), area: "E".into(), name: "Search API with snippets/highlights".into(), new_in_this_pass: false });
    out.push(Feature { id: "E043".into(), area: "E".into(), name: "SSR RTL search frontend".into(), new_in_this_pass: false });
    out.push(Feature { id: "E044".into(), area: "E".into(), name: "Dark mode".into(), new_in_this_pass: false });
    out.push(Feature { id: "E045".into(), area: "E".into(), name: "Keyboard-accessible suggestions".into(), new_in_this_pass: false });
    out.push(Feature { id: "E046".into(), area: "E".into(), name: "TUI crawler manager".into(), new_in_this_pass: false });
    out.push(Feature { id: "E047".into(), area: "E".into(), name: "50-level search benchmark ladder".into(), new_in_this_pass: false });
    out.push(Feature { id: "N220".into(), area: "L".into(), name: "External JSON lexicon replaces hard-coded synonym/concept match table".into(), new_in_this_pass: true });
    out.push(Feature { id: "N221".into(), area: "L".into(), name: "Seed lexicon shipped as seeds/lexicon.json".into(), new_in_this_pass: true });
    out.push(Feature { id: "N222".into(), area: "L".into(), name: "Runtime growable lexicon persisted atomically to data/lexicon.json".into(), new_in_this_pass: true });
    out.push(Feature { id: "N223".into(), area: "L".into(), name: "ZWNJ-insensitive canonical lexicon keys".into(), new_in_this_pass: true });
    out.push(Feature { id: "N224".into(), area: "L".into(), name: "Automatic reverse translation links (fa<->en)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N225".into(), area: "L".into(), name: "Lexicon merges seed + runtime overlay on every index build".into(), new_in_this_pass: true });
    out.push(Feature { id: "N226".into(), area: "L".into(), name: "Lexicon entries carry translations, synonyms, related terms, meaning, topic, provenance".into(), new_in_this_pass: true });
    out.push(Feature { id: "N227".into(), area: "L".into(), name: "Lexicon multi-word expansion tokenized at query scoring time".into(), new_in_this_pass: true });
    out.push(Feature { id: "N228".into(), area: "L".into(), name: "Lexicon related terms soft-expand queries without satisfying coverage".into(), new_in_this_pass: true });
    out.push(Feature { id: "N229".into(), area: "L".into(), name: "Lexicon-aware related search enrichment".into(), new_in_this_pass: true });
    out.push(Feature { id: "N230".into(), area: "L".into(), name: "Keyless Google Translate gtx provider".into(), new_in_this_pass: true });
    out.push(Feature { id: "N231".into(), area: "L".into(), name: "MyMemory translation fallback provider with response validation".into(), new_in_this_pass: true });
    out.push(Feature { id: "N232".into(), area: "L".into(), name: "Automatic unknown-term selection from corpus titles/meta/headings/vocabulary".into(), new_in_this_pass: true });
    out.push(Feature { id: "N233".into(), area: "L".into(), name: "Background auto-lexicon growth loop with persistent JSON save".into(), new_in_this_pass: true });
    out.push(Feature { id: "N234".into(), area: "L".into(), name: "Live lexicon hot-swap into running index without rebuilding postings".into(), new_in_this_pass: true });
    out.push(Feature { id: "N235".into(), area: "L".into(), name: "Sorter AI agent config loaded from .env at the repo root and process env".into(), new_in_this_pass: true });
    out.push(Feature { id: "N236".into(), area: "L".into(), name: "Sorter agent defaults: openai / http://localhost:20128/v1 / oc/deepseek-v4.1-flash-free".into(), new_in_this_pass: true });
    out.push(Feature { id: "N237".into(), area: "L".into(), name: "Sorter agent OpenAI-compatible chat-completions client with optional bearer key".into(), new_in_this_pass: true });
    out.push(Feature { id: "N238".into(), area: "L".into(), name: "Sorter agent structured word enrichment (translations/synonyms/related/meaning/topic)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N239".into(), area: "L".into(), name: "Sorter agent JSON extraction tolerant of code fences/prose".into(), new_in_this_pass: true });
    out.push(Feature { id: "N240".into(), area: "L".into(), name: "Sorter agent hallucinated-key filtering against requested words".into(), new_in_this_pass: true });
    out.push(Feature { id: "N241".into(), area: "L".into(), name: "Sorter agent graceful degradation to keyless translation when unavailable".into(), new_in_this_pass: true });
    out.push(Feature { id: "N242".into(), area: "L".into(), name: "Background sorter agent loop with telemetry (/api/v1/sorter)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N243".into(), area: "L".into(), name: "CLI --sorter-agent / --no-sorter-agent and --no-auto-lexicon server flags".into(), new_in_this_pass: true });
    out.push(Feature { id: "N244".into(), area: "L".into(), name: "Manual sorter cycle trigger POST /api/v1/sorter/run".into(), new_in_this_pass: true });
    out.push(Feature { id: "N245".into(), area: "L".into(), name: "Lexicon inspection API GET /api/v1/lexicon?term=".into(), new_in_this_pass: true });
    out.push(Feature { id: "N246".into(), area: "L".into(), name: "Lexicon growth API POST /api/v1/lexicon/grow?word=".into(), new_in_this_pass: true });
    out.push(Feature { id: "N247".into(), area: "L".into(), name: "Automatic site-topic classifier from growing lexicon + title keyword IDF".into(), new_in_this_pass: true });
    out.push(Feature { id: "N248".into(), area: "L".into(), name: "Site topic profiles persisted to <data>/topics.json with atomic rename".into(), new_in_this_pass: true });
    out.push(Feature { id: "N249".into(), area: "L".into(), name: "Sorter-agent enrichment of site profiles (labels, keywords, Persian summary)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N250".into(), area: "L".into(), name: "Topic rebuild preserves agent-written summaries".into(), new_in_this_pass: true });
    out.push(Feature { id: "N251".into(), area: "L".into(), name: "Topics inspection API GET /api/v1/topics?domain=".into(), new_in_this_pass: true });
    out.push(Feature { id: "N252".into(), area: "L".into(), name: "CLI lexicon/topics/sorter commands".into(), new_in_this_pass: true });
    out.push(Feature { id: "N253".into(), area: "L".into(), name: ".env.example template with sorter and lexicon settings".into(), new_in_this_pass: true });
    out.push(Feature { id: "N254".into(), area: "L".into(), name: "Feature pack modularized into config/lexicon/translate/topics/sorter modules".into(), new_in_this_pass: true });
    out.push(Feature { id: "N255".into(), area: "M".into(), name: "Query intent classification into 7 classes".into(), new_in_this_pass: true });
    out.push(Feature { id: "N256".into(), area: "M".into(), name: "Persian intent label in search response and UI badge".into(), new_in_this_pass: true });
    out.push(Feature { id: "N257".into(), area: "M".into(), name: "Query language auto-detection (fa/en/ar/und)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N258".into(), area: "M".into(), name: "Query topic inference from bilingual lexicon".into(), new_in_this_pass: true });
    out.push(Feature { id: "N259".into(), area: "M".into(), name: "Topic-aware ranking prior (gentle per-topic boost)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N260".into(), area: "M".into(), name: "Transactional/how-to intent content marker boost".into(), new_in_this_pass: true });
    out.push(Feature { id: "N261".into(), area: "M".into(), name: "topic: and cat: query operator".into(), new_in_this_pass: true });
    out.push(Feature { id: "N262".into(), area: "M".into(), name: "Topic-filtered search over auto document topics".into(), new_in_this_pass: true });
    out.push(Feature { id: "N263".into(), area: "M".into(), name: "Near-duplicate title suppression within a domain".into(), new_in_this_pass: true });
    out.push(Feature { id: "N264".into(), area: "M".into(), name: "Near-duplicate body verification before suppression".into(), new_in_this_pass: true });
    out.push(Feature { id: "N265".into(), area: "M".into(), name: "Persian-to-Latin transliteration engine".into(), new_in_this_pass: true });
    out.push(Feature { id: "N266".into(), area: "M".into(), name: "Query acronym detection and lexicon expansion".into(), new_in_this_pass: true });
    out.push(Feature { id: "N267".into(), area: "M".into(), name: "Query refinement suggestions from lexicon relations".into(), new_in_this_pass: true });
    out.push(Feature { id: "N268".into(), area: "M".into(), name: "Topic facet counts across result window".into(), new_in_this_pass: true });
    out.push(Feature { id: "N269".into(), area: "M".into(), name: "Language facet counts across result window".into(), new_in_this_pass: true });
    out.push(Feature { id: "N270".into(), area: "M".into(), name: "Domain facet counts across result window".into(), new_in_this_pass: true });
    out.push(Feature { id: "N271".into(), area: "M".into(), name: "Publication-year facet counts across result window".into(), new_in_this_pass: true });
    out.push(Feature { id: "N272".into(), area: "M".into(), name: "Newest-first sort option in search API".into(), new_in_this_pass: true });
    out.push(Feature { id: "N273".into(), area: "M".into(), name: "Query suggestions returned in search response".into(), new_in_this_pass: true });
    out.push(Feature { id: "N274".into(), area: "M".into(), name: "Question detection (؟/? and interrogative terms)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N275".into(), area: "M".into(), name: "Operator-presence detection in query metadata".into(), new_in_this_pass: true });
    out.push(Feature { id: "N276".into(), area: "M".into(), name: "GET /api/v1/query-intel endpoint".into(), new_in_this_pass: true });
    out.push(Feature { id: "N277".into(), area: "M".into(), name: "GET /api/v1/transliterate endpoint".into(), new_in_this_pass: true });
    out.push(Feature { id: "N278".into(), area: "M".into(), name: "Structured SearchOut intent/topic/lang metadata".into(), new_in_this_pass: true });
    out.push(Feature { id: "N279".into(), area: "M".into(), name: "Result topic label in API hits".into(), new_in_this_pass: true });
    out.push(Feature { id: "N280".into(), area: "M".into(), name: "Intent badge on results page".into(), new_in_this_pass: true });
    out.push(Feature { id: "N281".into(), area: "M".into(), name: "Query topic badge on results page".into(), new_in_this_pass: true });
    out.push(Feature { id: "N282".into(), area: "M".into(), name: "Query language badge on results page".into(), new_in_this_pass: true });
    out.push(Feature { id: "N283".into(), area: "M".into(), name: "Question and operator metadata badges".into(), new_in_this_pass: true });
    out.push(Feature { id: "N284".into(), area: "M".into(), name: "Per-result topic badge from lexicon".into(), new_in_this_pass: true });
    out.push(Feature { id: "N285".into(), area: "M".into(), name: "Relevance/newest sort toggle links".into(), new_in_this_pass: true });
    out.push(Feature { id: "N286".into(), area: "M".into(), name: "Clickable topic facet chips with counts".into(), new_in_this_pass: true });
    out.push(Feature { id: "N287".into(), area: "M".into(), name: "Clickable language facet chips with counts".into(), new_in_this_pass: true });
    out.push(Feature { id: "N288".into(), area: "M".into(), name: "Clickable domain facet chips with counts".into(), new_in_this_pass: true });
    out.push(Feature { id: "N289".into(), area: "M".into(), name: "Clickable year facet chips with counts".into(), new_in_this_pass: true });
    out.push(Feature { id: "N290".into(), area: "M".into(), name: "Active facet chip toggles/removes its operator".into(), new_in_this_pass: true });
    out.push(Feature { id: "N291".into(), area: "M".into(), name: "Advanced search tools panel (domain/lang/topic/year)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N292".into(), area: "M".into(), name: "Datalist autocomplete for site/topic filters".into(), new_in_this_pass: true });
    out.push(Feature { id: "N293".into(), area: "M".into(), name: "Clear-query button inside search box".into(), new_in_this_pass: true });
    out.push(Feature { id: "N294".into(), area: "M".into(), name: "Voice search via Web Speech API".into(), new_in_this_pass: true });
    out.push(Feature { id: "N295".into(), area: "M".into(), name: "Copy search link button with clipboard fallback".into(), new_in_this_pass: true });
    out.push(Feature { id: "N296".into(), area: "M".into(), name: "Web Share API share button with clipboard fallback".into(), new_in_this_pass: true });
    out.push(Feature { id: "N297".into(), area: "M".into(), name: "Print-friendly results button".into(), new_in_this_pass: true });
    out.push(Feature { id: "N298".into(), area: "M".into(), name: "Help dialog listing operators and shortcuts".into(), new_in_this_pass: true });
    out.push(Feature { id: "N299".into(), area: "M".into(), name: "Question-mark keyboard shortcut for help dialog".into(), new_in_this_pass: true });
    out.push(Feature { id: "N300".into(), area: "M".into(), name: "Recent-search chips restored on results page".into(), new_in_this_pass: true });
    out.push(Feature { id: "N301".into(), area: "M".into(), name: "Homepage topic chips with site counts".into(), new_in_this_pass: true });
    out.push(Feature { id: "N302".into(), area: "M".into(), name: "Homepage site cards showing auto topic/summary".into(), new_in_this_pass: true });
    out.push(Feature { id: "N303".into(), area: "M".into(), name: "Previous/next pagination controls".into(), new_in_this_pass: true });
    out.push(Feature { id: "N304".into(), area: "M".into(), name: "Sticky results topbar, skip link, reduced-motion and print CSS".into(), new_in_this_pass: true });
    out.push(Feature { id: "N305".into(), area: "N".into(), name: "Streaming AI Overview card on search result pages (SSE)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N306".into(), area: "N".into(), name: "Dedicated AI Mode chat page at /ai with full-height layout".into(), new_in_this_pass: true });
    out.push(Feature { id: "N307".into(), area: "N".into(), name: "AI Mode submit pill inside the search box".into(), new_in_this_pass: true });
    out.push(Feature { id: "N308".into(), area: "N".into(), name: "AI Mode tab in results navigation".into(), new_in_this_pass: true });
    out.push(Feature { id: "N309".into(), area: "N".into(), name: "Results tabs: All, AI Mode, News and Sites".into(), new_in_this_pass: true });
    out.push(Feature { id: "N310".into(), area: "N".into(), name: "Sites vertical grouping results into domain cards".into(), new_in_this_pass: true });
    out.push(Feature { id: "N311".into(), area: "N".into(), name: "AI Overview staged loading indicator (searching/reading/writing/composing)".into(), new_in_this_pass: true });
    out.push(Feature { id: "N312".into(), area: "N".into(), name: "Animated shimmer skeleton placeholders for AI answers".into(), new_in_this_pass: true });
    out.push(Feature { id: "N313".into(), area: "N".into(), name: "Right-side AI source cards with favicon, domain and topic".into(), new_in_this_pass: true });
    out.push(Feature { id: "N314".into(), area: "N".into(), name: "Inline [n] citation markers in AI answers".into(), new_in_this_pass: true });
    out.push(Feature { id: "N315".into(), area: "N".into(), name: "Collapsible AI Overview with show-more/show-less toggle".into(), new_in_this_pass: true });
    out.push(Feature { id: "N316".into(), area: "N".into(), name: "Copy AI answer button with clipboard feedback".into(), new_in_this_pass: true });
    out.push(Feature { id: "N317".into(), area: "N".into(), name: "Continue in AI Mode link prefilled with the query".into(), new_in_this_pass: true });
    out.push(Feature { id: "N318".into(), area: "N".into(), name: "Grounded extractive fallback answers in Persian and English".into(), new_in_this_pass: true });
    out.push(Feature { id: "N319".into(), area: "N".into(), name: "OpenAI-compatible SSE streaming client over reqwest bytes_stream".into(), new_in_this_pass: true });
    out.push(Feature { id: "N320".into(), area: "N".into(), name: "Non-SSE JSON chat-completion response fallback".into(), new_in_this_pass: true });
    out.push(Feature { id: "N321".into(), area: "N".into(), name: "Multi-turn chat history window passed to AI agent".into(), new_in_this_pass: true });
    out.push(Feature { id: "N322".into(), area: "N".into(), name: "Thread creation and continuation via /api/v1/ai/stream thread parameter".into(), new_in_this_pass: true });
    out.push(Feature { id: "N323".into(), area: "N".into(), name: "AI Mode sidebar with recent conversation threads".into(), new_in_this_pass: true });
    out.push(Feature { id: "N324".into(), area: "N".into(), name: "Sidebar thread search/filter input".into(), new_in_this_pass: true });
    out.push(Feature { id: "N325".into(), area: "N".into(), name: "Thread rename API with ownership check".into(), new_in_this_pass: true });
    out.push(Feature { id: "N326".into(), area: "N".into(), name: "Thread delete button and API".into(), new_in_this_pass: true });
    out.push(Feature { id: "N327".into(), area: "N".into(), name: "Localized follow-up suggestion chips under AI answers".into(), new_in_this_pass: true });
    out.push(Feature { id: "N328".into(), area: "N".into(), name: "Per-message thumbs up/down feedback persisted in SQLite".into(), new_in_this_pass: true });
    out.push(Feature { id: "N329".into(), area: "N".into(), name: "AI agent telemetry endpoint /api/v1/ai/status".into(), new_in_this_pass: true });
    out.push(Feature { id: "N330".into(), area: "N".into(), name: "Non-streaming JSON AI overview endpoint /api/v1/ai/overview".into(), new_in_this_pass: true });
    out.push(Feature { id: "N331".into(), area: "N".into(), name: "SQLite-backed AI overview answer cache with source snapshot".into(), new_in_this_pass: true });
    out.push(Feature { id: "N332".into(), area: "N".into(), name: "Notebooks list, create and delete APIs and dialogs".into(), new_in_this_pass: true });
    out.push(Feature { id: "N333".into(), area: "N".into(), name: "Notebook notes add and delete".into(), new_in_this_pass: true });
    out.push(Feature { id: "N334".into(), area: "N".into(), name: "Guest identity cookie for anonymous chat persistence".into(), new_in_this_pass: true });
    out.push(Feature { id: "N335".into(), area: "N".into(), name: "HttpOnly SameSite session cookie for authenticated users".into(), new_in_this_pass: true });
    out.push(Feature { id: "N336".into(), area: "N".into(), name: "User signup with username/password/email validation".into(), new_in_this_pass: true });
    out.push(Feature { id: "N337".into(), area: "N".into(), name: "Iterated salted password hashing and login verification".into(), new_in_this_pass: true });
    out.push(Feature { id: "N338".into(), area: "N".into(), name: "Logout endpoint clearing the session cookie".into(), new_in_this_pass: true });
    out.push(Feature { id: "N339".into(), area: "N".into(), name: "Profile update for display name and email".into(), new_in_this_pass: true });
    out.push(Feature { id: "N340".into(), area: "N".into(), name: "Account dashboard page with thread/message/notebook/search stats".into(), new_in_this_pass: true });
    out.push(Feature { id: "N341".into(), area: "N".into(), name: "Per-user and per-guest recent search logging".into(), new_in_this_pass: true });
    out.push(Feature { id: "N342".into(), area: "N".into(), name: "Colored initial avatar generated from username".into(), new_in_this_pass: true });
    out.push(Feature { id: "N343".into(), area: "N".into(), name: "Header account widget with login/signup or avatar".into(), new_in_this_pass: true });
    out.push(Feature { id: "N344".into(), area: "N".into(), name: "Server-rendered login and signup pages".into(), new_in_this_pass: true });
    out.push(Feature { id: "N345".into(), area: "N".into(), name: "Server-rendered account profile and activity page".into(), new_in_this_pass: true });
    out.push(Feature { id: "N346".into(), area: "N".into(), name: "Auto-resizing AI Mode composer textarea".into(), new_in_this_pass: true });
    out.push(Feature { id: "N347".into(), area: "N".into(), name: "Typing cursor animation during AI streaming".into(), new_in_this_pass: true });
    out.push(Feature { id: "N348".into(), area: "N".into(), name: "Client-side Markdown renderer: headings, lists, tables, code, quotes".into(), new_in_this_pass: true });
    out.push(Feature { id: "N349".into(), area: "N".into(), name: "Threads and notebooks scoped by stable user or guest identity key".into(), new_in_this_pass: true });
    out.push(Feature { id: "N350".into(), area: "N".into(), name: "Assistant message source snapshots persisted per message".into(), new_in_this_pass: true });
    out.push(Feature { id: "N351".into(), area: "N".into(), name: "Favicon source chips in AI Mode message bubbles".into(), new_in_this_pass: true });
    out.push(Feature { id: "N352".into(), area: "N".into(), name: "AI_AGENT_* env configuration with SORTER_AGENT_* credential fallback".into(), new_in_this_pass: true });
    out.push(Feature { id: "N353".into(), area: "N".into(), name: "CLI --ai-agent and --no-ai-agent service overrides".into(), new_in_this_pass: true });
    out.push(Feature { id: "N354".into(), area: "N".into(), name: "About page with live index stats and API overview".into(), new_in_this_pass: true });
    out.push(Feature { id: "O401".into(), area: "O".into(), name: "React + TypeScript + Vite single-page frontend under web".into(), new_in_this_pass: true });
    out.push(Feature { id: "O402".into(), area: "O".into(), name: "Vite production bundle served by Rust at /app.js and /app.css".into(), new_in_this_pass: true });
    out.push(Feature { id: "O403".into(), area: "O".into(), name: "SPA page routes for home, search, AI Mode, login, signup, account and about".into(), new_in_this_pass: true });
    out.push(Feature { id: "O404".into(), area: "O".into(), name: "Minimal Google-like home page with search box and quiet links only".into(), new_in_this_pass: true });
    out.push(Feature { id: "O405".into(), area: "O".into(), name: "Removed homepage trending chips, topic grids and promotional clutter".into(), new_in_this_pass: true });
    out.push(Feature { id: "O406".into(), area: "O".into(), name: "Lightweight client router with History API navigation".into(), new_in_this_pass: true });
    out.push(Feature { id: "O407".into(), area: "O".into(), name: "Persistent display settings drawer (theme, language, font, density, accent)".into(), new_in_this_pass: true });
    out.push(Feature { id: "O408".into(), area: "O".into(), name: "Animation toggle and reset-preferences control in settings".into(), new_in_this_pass: true });
    out.push(Feature { id: "O409".into(), area: "O".into(), name: "System/light/dark theme preference with live OS change tracking".into(), new_in_this_pass: true });
    out.push(Feature { id: "O410".into(), area: "O".into(), name: "Automatic RTL/LTR direction switching from query or page language".into(), new_in_this_pass: true });
    out.push(Feature { id: "O411".into(), area: "O".into(), name: "Manual language override: auto, Persian RTL, English LTR".into(), new_in_this_pass: true });
    out.push(Feature { id: "O412".into(), area: "O".into(), name: "Font-size scaling (small, medium, large) via CSS variables".into(), new_in_this_pass: true });
    out.push(Feature { id: "O413".into(), area: "O".into(), name: "Comfortable/compact density preference".into(), new_in_this_pass: true });
    out.push(Feature { id: "O414".into(), area: "O".into(), name: "Four accent palettes (amber, blue, rose, emerald)".into(), new_in_this_pass: true });
    out.push(Feature { id: "O415".into(), area: "O".into(), name: "Advanced search filters moved into the settings drawer".into(), new_in_this_pass: true });
    out.push(Feature { id: "O416".into(), area: "O".into(), name: "Advanced filters combine site, language, topic and date operators".into(), new_in_this_pass: true });
    out.push(Feature { id: "O417".into(), area: "O".into(), name: "SVG icon system replacing emoji throughout the UI".into(), new_in_this_pass: true });
    out.push(Feature { id: "O418".into(), area: "O".into(), name: "Account menu replacing scattered top-bar links".into(), new_in_this_pass: true });
    out.push(Feature { id: "O419".into(), area: "O".into(), name: "Focused results page with tabs, did-you-mean, pagination and compact actions".into(), new_in_this_pass: true });
    out.push(Feature { id: "O420".into(), area: "O".into(), name: "AI Overview card with loading stages, source cards and follow-up chips".into(), new_in_this_pass: true });
    out.push(Feature { id: "O421".into(), area: "O".into(), name: "Streaming AI Mode chat with sidebar and threads (notebooks removed)".into(), new_in_this_pass: true });
    out.push(Feature { id: "O422".into(), area: "O".into(), name: "Safe client-side Markdown renderer for streamed AI answers".into(), new_in_this_pass: true });
    out.push(Feature { id: "O423".into(), area: "O".into(), name: "Natural, direct AI prompt and fallback tone (answer first, no boilerplate)".into(), new_in_this_pass: true });
    out.push(Feature { id: "O424".into(), area: "O".into(), name: "Fallback answers extract snippet sentences instead of site titles".into(), new_in_this_pass: true });
    out.push(Feature { id: "O425".into(), area: "O".into(), name: "Source-diverse sentence selection with query-overlap ranking and dedup".into(), new_in_this_pass: true });
    out.push(Feature { id: "O426".into(), area: "O".into(), name: "Same-script synonym expansions no longer satisfy subject coverage".into(), new_in_this_pass: true });
    out.push(Feature { id: "O427".into(), area: "O".into(), name: "Cross-script translations still count as concept coverage".into(), new_in_this_pass: true });
    out.push(Feature { id: "O428".into(), area: "O".into(), name: "Joined Persian compound splitting into two vocabulary terms".into(), new_in_this_pass: true });
    out.push(Feature { id: "O429".into(), area: "O".into(), name: "Adjacent-term phrase bonus for contiguous query bigrams".into(), new_in_this_pass: true });
    out.push(Feature { id: "O430".into(), area: "O".into(), name: "Settings drawer, responsive mobile layout and print/reduced-motion CSS".into(), new_in_this_pass: true });
    out.push(Feature { id: "P431".into(), area: "P".into(), name: "Glassmorphism cards across search, AI and account surfaces".into(), new_in_this_pass: true });
    out.push(Feature { id: "P432".into(), area: "P".into(), name: "Large centered glass logo and gradient wordmark on the homepage".into(), new_in_this_pass: true });
    out.push(Feature { id: "P433".into(), area: "P".into(), name: "Single search affordance: visible search icon and labelled submit pill".into(), new_in_this_pass: true });
    out.push(Feature { id: "P434".into(), area: "P".into(), name: "Homepage AI Mode start button moved to the top corner".into(), new_in_this_pass: true });
    out.push(Feature { id: "P435".into(), area: "P".into(), name: "GET /api/v1/home with live stats, recent magazine posts, top domains and languages".into(), new_in_this_pass: true });
    out.push(Feature { id: "P436".into(), area: "P".into(), name: "Homepage magazine feed of recent article pages from indexed sites".into(), new_in_this_pass: true });
    out.push(Feature { id: "P437".into(), area: "P".into(), name: "Magazine feed excludes archives, contact/about, ads and recruitment pages".into(), new_in_this_pass: true });
    out.push(Feature { id: "P438".into(), area: "P".into(), name: "Three homepage stat cards with real SVG charts".into(), new_in_this_pass: true });
    out.push(Feature { id: "P439".into(), area: "P".into(), name: "Top-domain bar chart, language share bars and crawler queue stacked bar".into(), new_in_this_pass: true });
    out.push(Feature { id: "P440".into(), area: "P".into(), name: "Homepage stat cards link to live stats and about page".into(), new_in_this_pass: true });
    out.push(Feature { id: "P441".into(), area: "P".into(), name: "Guest AI Mode notice: sign in to save chats".into(), new_in_this_pass: true });
    out.push(Feature { id: "P442".into(), area: "P".into(), name: "Notebook panel and notebook UI removed from AI Mode and account pages".into(), new_in_this_pass: true });
    out.push(Feature { id: "P443".into(), area: "P".into(), name: "Results and AI Overview aligned to the page start (right RTL / left LTR)".into(), new_in_this_pass: true });
    out.push(Feature { id: "P444".into(), area: "P".into(), name: "Thin separators between individual search results".into(), new_in_this_pass: true });
    out.push(Feature { id: "P445".into(), area: "P".into(), name: "AI sources prefer specific article pages over site homepages".into(), new_in_this_pass: true });
    out.push(Feature { id: "P446".into(), area: "P".into(), name: "AI excerpts are complete query-relevant page sentences, not SERP teasers".into(), new_in_this_pass: true });
    out.push(Feature { id: "P447".into(), area: "P".into(), name: "AI fallback picks the strongest sentence across all sources as the lead".into(), new_in_this_pass: true });
    out.push(Feature { id: "P448".into(), area: "P".into(), name: "AI cleanup strips prices, view counts, author stamps and navigation boilerplate".into(), new_in_this_pass: true });
    out.push(Feature { id: "P449".into(), area: "P".into(), name: "Persian learning/teaching/price terms are required subject concepts in ranking".into(), new_in_this_pass: true });
    out.push(Feature { id: "P450".into(), area: "P".into(), name: "Homepages are down-ranked for informational queries in favour of specific articles".into(), new_in_this_pass: true });
    out.push(Feature { id: "P451".into(), area: "P".into(), name: "Low-value search filtering for dictionary junk, error pages and loading shells".into(), new_in_this_pass: true });
    out.push(Feature { id: "P452".into(), area: "P".into(), name: "Long how-to stopword handling for colloquial Persian questions".into(), new_in_this_pass: true });
    let q: &[(&str, &str)] = &[
        ("V453", "Two-column results layout with AI Overview attached on the opposite side"),
        ("V454", "Results layout collapses cleanly to a single column at <=900px"),
        ("V455", "AI Mode thread and composer centered via auto inline margins"),
        ("V456", "/about renders live stats using domain count (fixes React array-object crash)"),
        ("V457", "Mobile-only AI Mode sidebar buttons hidden on desktop and shown in mobile drawer"),
        ("V458", "Results URL/breadcrumb percent-decoding for readable Persian paths"),
        ("V459", "AI Overview prompt answers the user's question directly from sources"),
        ("V460", "AI Mode prompt frames search as a tool, keeps memory and answers first"),
        ("V461", "Fast web-fetch tool fetches top sources with timeout and byte caps"),
        ("V462", "HTML-to-text fetch extractor strips scripts, styles, nav, header, footer and aside"),
        ("V463", "Fetch sentence extractor prefers definitional verb-bearing sentences and skips chrome"),
        ("V464", "AI retrieval prefers article pages and skips listing pages"),
        ("V465", "Lexicon sanitizer rejects malformed machine translations, markup fragments and URLs"),
        ("V466", "Fallback extractor requires subject overlap and filters marketing/list-heavy sentences"),
        ("V467", "Index-time Persian compound decompounding connects joined and spaced spellings"),
        ("V468", "Script-aware prior demotes non-title English pages for Persian queries"),
        ("V469", "Configurable crawler worker pool defaults to 20 workers"),
        ("V470", "Role split: 5 new-site, 10 main-section and 5 misc/news pagination workers"),
        ("V471", "Worker role classifier recognizes /main, /news, /blog hubs and /news/pageN pagination"),
        ("V472", "Auto-crawl seeds new sites, main sections and pagination candidates under role quotas"),
        ("V473", "/api/v1/crawler exposes worker count, role plan and last per-role counts"),
        ("V474", "CLI flags for crawler worker pool size and per-role counts"),
        ("V475", "Default auto-crawl batch follows the worker pool size (up to 64)"),
        ("V476", "Rust tests for joined-compound ranking, AI prompt/fallback and worker role planning"),
        ("V477", "Search heals duplicate document ids so postings/snippets resolve to the right page"),
        ("V478", "Query-time compound splitting keeps lexicon translations and requires phrase adjacency"),
    ];
    for (id, name) in q {
        out.push(Feature { id: (*id).into(), area: "V".into(), name: (*name).into(), new_in_this_pass: true });
    }
    let w: &[(&str, &str)] = &[
        ("W479", "SOUL.md agent charter loaded into the system prompt via include_str"),
        ("W480", "AI agent may only search the index through the search_begard tool call"),
        ("W481", "Arbitrary page fetching removed from live AI retrieval (index-only tool grounding)"),
        ("W482", "First AI turn forces the search_begard tool call via named tool_choice"),
        ("W483", "Tool-call loop keeps multi-round messages and attaches retrieved sources to the answer"),
        ("W484", "Fallback answer states no reliable indexed result and offers labelled general guidance"),
        ("W485", "Results + AI Overview two-column layout constrained to a centered 1174px grid"),
        ("W486", "AI Overview column sticks to the opposite side of the results (RTL left / LTR right)"),
        ("W487", "Results column caps at 740px and AI column at 410px to prevent full-width stretching"),
        ("W488", "Soft-AND coverage relaxation keeps partial matches when strict AND yields < 3 top docs"),
        ("W489", "آموزش/آموزشی treated as optional intent words while یادگیری stays mandatory subject coverage"),
        ("W490", "RM3 pseudo-relevance feedback expands top-10 candidate terms with IDF weighting"),
        ("W491", "Sequential Dependence Model ordered-bigram frequency saturation bonus"),
        ("W492", "Title contiguous-phrase bonus separated from body phrase matches"),
        ("W493", "Single-term title identity boost tuned against history/interlanguage page dominance"),
        ("W494", "AI fallback excerpt extractor stops dropping meaningful tokens such as parentheses and years"),
        ("W495", "Definitional fallback demotes event/ceremony sentences and keeps sentence punctuation"),
        ("W496", "Wikipedia navbox tokens (ن ب و, category labels) filtered from AI excerpts"),
        ("W497", "Low-value document flags precomputed at index build instead of per posting (multi-term queries 90x faster)"),
        ("W498", "Near-duplicate dedupe caches per-document word sets and only inspects the top result window"),
        ("W499", "SOUL.md rewritten in English as an explicit autonomous agent charter with review-first, answer-over-summary, 10-line good / 15-line failed-search rules"),
        ("W500", "search_begard tool schema gains a required top_k result-count parameter, clamped to the configured maximum at runtime"),
        ("W501", "Tool prompts instruct the agent to review SOUL.md first, call search_begard with query+top_k, then judge result relevance"),
        ("W502", "Prompt rules require an own-words answer of at least 10 lines for good results and at least 15 lines of honest explanation for a wrong/empty search"),
        ("W503", "Extractive fallback relevance gate emits answer-first output for good results and a 15-line failed-search explanation listing checked sources for weak/empty results"),
    ];
    for (id, name) in w {
        out.push(Feature { id: (*id).into(), area: "W".into(), name: (*name).into(), new_in_this_pass: true });
    }
    let x: &[(&str, &str)] = &[
        ("X505", "Per-agent CLI switches: all agents off by default, explicit --no-* wins and overrides .env"),
        ("X506", "--sorter-agent / --no-sorter-agent controls the sorter agent; disabling also stops the auto-lexicon loop"),
        ("X507", "--search-agent / --no-search-agent controls user-facing AI Overview and AI Mode (--ai-agent kept as alias)"),
        ("X508", "--finder-helper-agent / --no-finder-helper-agent controls the legacy finder-helper agent"),
        ("X509", "Disabled search agent rejects /api/v1/ai/overview and /api/v1/ai/stream with HTTP 503 instead of generating"),
        ("X510", "jsonGet ai_answer_json returns a disabled marker when the search agent is off"),
        ("X511", "/api/v1/ai/status exposes available/config.enabled; /api/v1/search-agent aliases it"),
        ("X512", "React AiStatusProvider hides the AI search pill, AI Mode tab/menu/CTA and AI Overview when off"),
        ("X513", "/ai renders a disabled notice with the --search-agent hint instead of starting SSE or chat threads"),
        ("X514", "FinderHelperConfig (FINDER_HELPER_AGENT_*) with endpoint/model fallback to SORTER_AGENT_* and secret-free public_info"),
        ("X515", "Finder-helper model discovery parses OpenAI-compatible data/models/array responses with dedup and bad-entry skipping"),
        ("X516", "Strict-JSON indexing probe benchmarks models on valid terms/topics/queries proposals plus latency"),
        ("X517", "SQLite finder_models, finder_benchmarks (bounded history) and finder_suggestions tables persist helper output"),
        ("X518", "Finder-helper cycle stores models, benchmark rows and sorter/index-management suggestions, preferring the best model"),
        ("X519", "Graceful finder-helper fallback keeps the configured/preferred sorter model when discovery or benchmarks fail"),
        ("X520", "GET /api/v1/finder-helper reports status/config/models/benchmarks/suggestions; POST /api/v1/finder-helper/run triggers a cycle"),
        ("X521", "Finder-helper background loop starts only when enabled; CLI `finder-helper [--run]` exposes the same state"),
        ("X522", "Rust tests cover default-off AI/sorter/finder config, model parsing, probe scoring, disabled cycle/fallback and AI gating"),
    ];
    for (id, name) in x {
        out.push(Feature { id: (*id).into(), area: "X".into(), name: (*name).into(), new_in_this_pass: true });
    }
    let y: &[(&str, &str)] = &[
        ("Y523", "Rebuilt search sections nav: segmented glass pill tabs with icons, clear active state and copy-link action"),
        ("Y524", "Backend `section=news` search parameter filters candidates to real news articles"),
        ("Y525", "`is_news_doc` classifier requires news-outlet or article-path/date/title signals and rejects homepages, wiki, topic/tag/category/archive/listing pages"),
        ("Y526", "News section orders dated articles newest-first, then relevance"),
        ("Y527", "News section renders Persian formatted dates on results and explains the filter in its empty state"),
        ("Y528", "AI is an inline section on the results page (full answer, sources, Continue in AI Mode) instead of leaving the page"),
        ("Y529", "Sites section has a header with domain count and an empty state; all/news sections keep pagination and suggestions only where relevant"),
        ("Y530", "Full multi-token/question queries no longer emit vocabulary-mutation suggestions (پیشنهاد garbage like چیست/چیستی/چیستند)"),
        ("Y531", "AI sidebar appears only in the All section; News and Sites stay focused without AI clutter"),
        ("Y532", "Rust tests cover news classifier articles/listings/homepages/wiki and question-suggestion guard"),
    ];
    for (id, name) in y {
        out.push(Feature { id: (*id).into(), area: "Y".into(), name: (*name).into(), new_in_this_pass: true });
    }
    let z: &[(&str, &str)] = &[
        ("Z533", "New `ai_pipeline` search-agent retrieval module: query understanding, intent classification, focused sub-query planning"),
        ("Z534", "Pipeline contextualizes short/follow-up questions against the latest user turn before planning"),
        ("Z535", "Comparison queries split into both entities; compound `و`/`and` questions split into clauses; how-to adds a tutorial sub-query"),
        ("Z536", "Multi-query candidate fusion with per-rank retrieval weights and score de-duplication by document position"),
        ("Z537", "Passage reranker scores term coverage, title/body/host fit, intent fit (definition/howto/news/list), quality priors and topic prior"),
        ("Z538", "Homepage, listing/topic/tag/category/search/cart pages and low-value shell docs are rejected as AI passages; weak incidental mentions below relative floor are dropped once a strong match exists"),
        ("Z539", "Adaptive refinement round runs intent/definition/translation sub-queries when first-round evidence is weak or thin"),
        ("Z540", "Sufficiency gate + confidence score decide whether answers have enough grounded evidence"),
        ("Z541", "Source selection keeps ≤2 passages per domain and emits selected passages as numbered `AiSource` excerpts"),
        ("Z542", "Pipeline stage progress is streamed as SSE `status` events during AI Overview and AI Mode retrieval"),
        ("Z543", "`/api/v1/ai/overview` response includes `search` metadata: intent, topic, confidence, sufficiency, query/round counts"),
        ("Z544", "Tool loop pre-attaches ranked planner evidence numbered [1]..[n] and allows `search_begard` refinement calls when needed"),
        ("Z545", "Consulted-source numbering is stable across planner evidence and tool results (duplicate URLs reuse their index)"),
        ("Z546", "Tool loop now permits up to 4 rounds and forces search only when no planner evidence was attached"),
        ("Z547", "Rewritten SOUL.md agent charter documents the understand/plan/search/rerank/refine/write pipeline and evidence rules"),
        ("Z548", "Rust tests cover pipeline intents, comparison splitting, listing rejection, domain diversity, follow-ups, refinement stages and AI agent fallback"),
        ("Z549", "`download` intent added; intent words (آموزش/دانلود/بهترین/توضیح…) are excluded from subject terms so a Python page still covers «آموزش پایتون»"),
        ("Z550", "AI agent defaults to the top 3 sources (AI_AGENT_MAX_SOURCES=3); the model is instructed to read each source's AI-summarized snippet and use only useful answer content"),
        ("Z551", "Definition/list/how-to answers require the subject in the source title or domain; incidental body mentions are penalized and rejected by the pipeline sufficiency gate and the extractive fallback gate"),
        ("Z552", "Auto-crawl defaults to a 60s cycle and 4 pages per tick; the docs.json hot-reload watcher shares the crawl lock to prevent duplicate rebuilds/memory blow-up"),
        ("Z553", "AI Overview cache key bumped to `ov:3:` so stale pre-pipeline answers are invalidated"),
        ("Z554", "Tests now 134: incidental definition mentions rejected, intent words excluded from subject coverage, how-to off-subject articles dropped"),
        ("Z555", "Extractive lead selection prefers subject-first definitional sentences and demotes continuation mentions (همچنین/also), so «آموزش پایتون» leads with the Python definition"),
        ("Z556", "One-word navigational queries match translated domain labels (بازار → cafebazaar), allow the site homepage/listing as the intended destination, rank host matches first, and extract the answer only from the top source"),
        ("Z557", "Navigational pipeline/fallback tests cover بازار → cafebazaar.ir homepage over Wikipedia Chrome Web Store mention"),
        ("Z558", "Brand + download queries (دانلود بازار) treat the matching domain homepage (cafebazaar.ir) as the destination; extractive answer takes the top source's first sentence for one-word navigational queries"),
        ("Z559", "Host-first ranking prefers the root-domain homepage over subdomains and deep pages (cafebazaar.ir over mag.cafebazaar.ir); navigational fallback ignores definition cues so the homepage's first sentence leads"),
        ("Z560", "Query planner always adds a bare-subject sub-query with intent words stripped («دانلود بازار» → «بازار»), so brand homepages enter the candidate pool for download/how-to queries"),
        ("Z561", "AI charter/prompts: own knowledge comes first; search_begard is an optional tool for fresh/current/local facts; use only relevant/consistent results with [n], ignore irrelevant/junk/contradictory results, and always give a complete helpful answer"),
    ];
    for (id, name) in z {
        out.push(Feature { id: (*id).into(), area: "Z".into(), name: (*name).into(), new_in_this_pass: true });
    }
    let aa = [
        ("AA562", "MWMBl-inspired match-feature ranker (`src/rank_features.rs`): per-field last-match position, matched length, match score, matched-term count and proportion for title/extract/domain/tokenized-domain/path"),
        ("AA563", "Ranker applies Mwmbl's exponential partial-match penalty (2^(matched−possible)) and rewards matches that end early in the field, so a full early title match beats scattered late body tokens"),
        ("AA564", "Ranker combines fields with Mwmbl weights (title 4×, extract 1×, domain 2×, tokenized domain 2×, path 1×), an exponential URL-length penalty and a domain-authority factor"),
        ("AA565", "Majority-terms gate prevents a document matching only half (or fewer) of a multi-term query from earning match-feature score; the bonus is applied to the top 250 candidate window for speed"),
        ("AA566", "Prefix matching for incomplete terms (word-prefix mode) plus exact word-boundary matching for complete queries, with tests for boundaries, early match, gates, domains and paths"),
        ("AA567", "Demand-driven gap seeding: `Store::gap_queries` reads recent search_log queries with 0–1 hits and the auto-crawler boosts frontier URLs whose domain/path matches those gap terms (Mwmbl seed-crawl idea: crawl where the index lacks content)"),
        ("AA568", "Gap terms use the shared index tokenizer, drop stopwords/one-char/numeric tokens, and add Persian→Latin transliteration aliases so «ماینکرفت» can match Latin URL/domain labels; URL paths are percent-decoded before matching"),
        ("AA569", "Frontier seed batches are round-robin interleaved across domains with a per-domain cap (`round_robin_by_domain`), so one large site cannot monopolize a seed round (Mwmbl seed-crawl rounds)"),
        ("AA570", "Question/function words are dropped from scoring whenever the query still has a content term, regardless of query length, so «ماینکرفت چیست» searches the subject instead of requiring «چیست» on the page (fixes unrelated SERPs for short questions)"),
        ("AA571", "Single-term queries prefer pages whose title/headings (or host label) contain the term over pages that only mention it in the body, when at least two titled matches exist; site: queries are exempt"),
    ];
    for (id, name) in aa {
        out.push(Feature { id: id.into(), area: "AA".into(), name: name.into(), new_in_this_pass: true });
    }
    let ab = [
        ("AB572", "Optional AI `web_fetch` OpenAI function tool (`src/ai_agent.rs`) alongside `search_begard`, enabled when `AI_AGENT_WEB_FETCH=true` (default for the search agent)"),
        ("AB573", "`web_fetch` SSRF guard (`fetch::is_blocked_host`) rejects localhost/.local/.internal/loopback/private/link-local/IPv6-ULA hosts; only public http(s), capped redirects, content-type, byte budget and title extraction"),
        ("AB574", "Tool loop executes `web_fetch`, emits a `fetching` SSE status, numbers/reuses sources stably as `[n]`, and returns a graceful failure message without inventing page content"),
        ("AB575", "SOUL.md and agent prompts allow optional `web_fetch` sparingly for precise factual/latest-news details missing from snippets, cite used pages, ignore irrelevant/contradictory text and keep own knowledge first"),
        ("AB576", "Live AI retrieval enrichment: for `news`/`factual` intents with `web_fetch` enabled, the top 1–2 source pages are fetched concurrently within `AI_AGENT_FETCH_TIMEOUT_MS` and the snippet is replaced with query-relevant page text (indexed snippet stays on failure)"),
        ("AB577", "CLI switches `--web-fetch`/`--no-web-fetch` override `AI_AGENT_WEB_FETCH`; `/api/v1/ai/status` exposes `config.web_fetch`; startup log reports web-fetch state; injectable FetchFn test covers blocked hosts and disabled config"),
        ("AB578", "MWMBl-style MMR diversity re-ranking (`src/mmr.rs`): bounded top window (50), lambda 0.7, similarity = 0.8 same-domain + 0.2 title/extract bag-of-words cosine, rank-based relevance; tests for duplicate demotion and tail preservation"),
        ("AB579", "MMR runs after near-duplicate-title suppression and before the per-domain cap, softly demoting same-domain/near-duplicate hits without dropping them (site: queries remain exempt)"),
        ("AB580", "MWMBl seed-domain productivity scoring: new `crawl_domain_stats` table in SQLite with EWMA new-pages/fetch (0.8/0.2 ≈ last 5 crawls), fetch/new-page counters and timestamps"),
        ("AB581", "Consecutive-stale streak per domain resets on a new page; `Store::stale_domains(6)` returns recently (24h) dry domains"),
        ("AB582", "Auto-crawler skips stale domains for new-site/deep-page seeding unless a demand-gap query explicitly boosts them (`crawler::skip_stale_seed`), and adds productivity boosts (`crawler::productivity_boost`) to candidate hosts and page priorities"),
        ("AB583", "Tests for domain productivity/stale tracking, stale-seed override, productivity boost clamping, live web-fetch intent gate; release rebuilt and live agent restarted with optional web fetch"),
    ];
    for (id, name) in ab {
        out.push(Feature { id: id.into(), area: "AB".into(), name: name.into(), new_in_this_pass: true });
    }
    let ac = [
        ("AC584", "Single-term queries with any title/host-label match restrict results to those pages (previously needed >=2 title matches, so brand queries like «مایکت» returned unrelated sites mentioning the brand in footer/body text)"),
        ("AC585", "When no title/host match exists, single-term queries prefer pages naming the term in meta description/headings over body-only mentions; body-only fallback still applies when no primary match exists"),
        ("AC586", "Test covers a titled brand homepage winning over three body-only mention pages; live search for «مایکت» now returns myket.ir only instead of shad.ir/tci.ir/namafar.ir/omidbank.ir"),
    ];
    for (id, name) in ac {
        out.push(Feature { id: id.into(), area: "AC".into(), name: name.into(), new_in_this_pass: true });
    }
    let ad = [
        ("AD587", "UI AI sorting toggle in the top bar next to settings/account plus a Settings > Search & AI switch with explanation; persisted in localStorage prefs (`aiSort`), hidden when search agent is off"),
        ("AD588", "`GET /api/v1/search?ai_sort=1` passes the top 50 results as JSON (`index/title/url/domain/snippet`) to the AI model after the normal search algorithm and applies the returned JSON permutation before facets, pagination and snippets are built"),
        ("AD589", "New pure module `src/ai_sort.rs`: strict JSON system/user prompt, robust order parser accepting `{order:[…]}`, wrapper keys, bare arrays, indices, objects or URLs, zero/one-based tolerance, dedupe and missing-result append"),
        ("AD590", "Standalone `POST /api/v1/ai-sort` accepts `{query, results:[…]}` JSON (max 50) and returns `{order, results, used_llm, took_ms, error}` reordered by relevance"),
        ("AD591", "Deterministic lexical fallback sorter (title/domain/snippet term scoring + original-rank tiebreak) reorders results when the LLM endpoint is disabled/rate-limited/times out, reports `ai_sort_error` and `ai_sort_used_llm=false`"),
        ("AD592", "LLM sort orders cached in SQLite `ai_cache` keyed by model + query + FNV hash of candidate URLs; index read lock is released during the network call and order is rejected if the index changed meanwhile; sitelink promotion is skipped so AI order is final"),
        ("AD593", "Config `AI_AGENT_SORT_ENABLED` (default true when search agent on), `AI_AGENT_SORT_TIMEOUT_SECS` (25s), CLI `--ai-sort`/`--no-ai-sort`, `/api/v1/ai/status` config fields, startup log reports ai-sort state; `.env.example` documented"),
        ("AD594", "Results page shows an AI sorting status banner (loading / sorted by AI with ms / local fallback / not applied + turn off) and tests cover message JSON, parser variants, heuristic ordering and `apply_order` (155 Rust tests pass)"),
    ];
    for (id, name) in ad {
        out.push(Feature { id: id.into(), area: "AD".into(), name: name.into(), new_in_this_pass: true });
    }
    let ae = [
        ("AE595", "AI sorting is off by default on the client (`aiSort: false`) and on the server (`AI_AGENT_SORT_ENABLED=false` default, `.env.example` false); toggle lives only in Settings > Search & AI and is hidden unless both search agent and ai-sort flag are on"),
        ("AE596", "Footer `Suggest a site` link on home, results and AI pages opens `/suggest-site`: an LLM-free textarea + submit form page (login-gated; signed-out users see sign-in/create-account actions)"),
        ("AE597", "`POST /api/v1/suggest-site` requires a valid logged-in session (401 for guests), finds http(s) URLs / bare domains in the free-form message deterministically (bounded 5, SSRF/localhost/private hosts rejected), and enqueues them with `user-suggest` source + priority 950 for the next crawl round"),
        ("AE598", "`Store::queue_suggest` upserts the frontier row (reactivating crawled/failed, leaving in-progress untouched) so the crawl-management agent picks user suggestions first in the next auto-crawl tick"),
        ("AE599", "Home search hero is full-width with a larger search box; top bar and panels span the full viewport with wider padding"),
        ("AE600", "AI Overview card is horizontal (answer left, sources right) with a shorter scrollable answer and related-site chips + related-news cards directly underneath; collapses to a column on small screens"),
        ("AE601", "Glassmorphism pass: page ambient gradient, translucent blur surfaces on top bar, section tabs, result list, cards, AI card and related boxes; results list/tabs span edge-to-edge with cards touching the page edges; `/suggest-site` page follows the same glass style"),
    ];
    for (id, name) in ae {
        out.push(Feature { id: id.into(), area: "AE".into(), name: name.into(), new_in_this_pass: true });
    }
    let af = [
        ("AF602", "Results AI sidebar is wider (`minmax(420px,46%)`) so indexed results yield space to the AI answer; related sites/news boxes sit beneath the AI card"),
        ("AF603", "AI Overview defaults to the first paragraph; a «بیشتر» button expands the full answer (pushing the boxes below down) and becomes an «^» collapse button when expanded"),
        ("AF604", "Inline mini chat box under the AI answer: submitting a question navigates straight into AI Mode chat (`/ai?q=…`)"),
        ("AF605", "Real `web_fetch` upgraded for agentic use: accepts `url` or `urls` (up to 4 concurrent live HTTP fetches, 2400-char readable excerpts, SSRF guards), tools/prompts require fetching for latest/current/verifiable facts, agent loop allows 6 rounds"),
        ("AF606", "Explicit URLs pasted in a query are really fetched server-side (`query_urls`) and become the primary numbered AI sources even without model tool calls"),
        ("AF607", "Live enrichment now fetches up to 3 news / 2 factual source pages with a longer 7s timeout and 1200-char excerpts before writing"),
        ("AF608", "Soft bright ambient gradient background plus liquid-glass result cards (per-result frosted gradient panels, specular inset highlights, hover lift) and boxed glass surfaces across the UI"),
    ];
    for (id, name) in af {
        out.push(Feature { id: id.into(), area: "AF".into(), name: name.into(), new_in_this_pass: true });
    }
    let ag = [
        ("AG609", "Home screen elements scaled down ~10% (hero mark, wordmark, tagline, search box, panels, post/stat cards, charts, footer)"),
        ("AG610", "AI overview/chat retrieval sends the top 50 indexed results to the model as a JSON candidate list (index, title, url, domain, snippet)"),
        ("AG611", "The model ranks/selects which candidate sites are relevant (`ai_sort::sort_with_llm`, serialized JSON prompt with deterministic heuristic fallback) so it works even without provider tool-calling"),
        ("AG612", "New full-page fetcher (`fetch_raw` + `fetch_page_full`, SSRF-guarded, up to 5000 chars of readable text) reads the selected real pages concurrently"),
        ("AG613", "Selected sites' full extracted text becomes the primary numbered AI sources (up to 4, distinct domains preferred, indexed snippets only as supplement) for both AI Overview and AI Mode chat"),
        ("AG614", "Explicit URLs pasted in a query are fetched full-text first (5000 chars) and merged as primary sources"),
        ("AG615", "SSE 'selecting' progress stage reports how many top results were sent to AI for site selection before full-text fetching; overview cache key bumped to ov:11"),
        ("AG616", "Selection/fetch pipeline runs server-side before generation, so AI answers rely on real page text even if the model never emits tool calls"),
    ];
    for (id, name) in ag {
        out.push(Feature { id: id.into(), area: "AG".into(), name: name.into(), new_in_this_pass: true });
    }
    let ah = [
        ("AH617", "Results-page liquid glass restored on all boxes: removed the transparent `.result` override so each indexed result is a frosted gradient glass card; AI card, related sites/news boxes, source cards, section tabs and top search bar get layered specular glass styling"),
        ("AH618", "Soft bright ambient gradient background now actually renders (removed the later duplicate `body` background override) with a stronger dark-theme gradient so glass surfaces visibly refract color"),
        ("AH619", "Search history stored per identity in SQLite `user_searches` (logged-in user or guest cookie) and exposed at `GET /api/v1/history` (20 recent, deduped) and `DELETE /api/v1/history` (all) / `?q=…` (one)"),
        ("AH620", "`GET /api/v1/search` on page 0 records the query in the caller's history; rapid duplicate logs within 120s are collapsed"),
        ("AH621", "SearchBox history dropdown: focusing an empty search box shows recent searches with a clock icon, each clickable to re-run, per-item remove (×) and clear-all (پاک کردن همه)"),
        ("AH622", "History is mirrored to localStorage (`begard_search_history_v1`) and merged with the server list so guests see history instantly and across reloads"),
        ("AH623", "Searches from results pages and AI Mode are recorded into history automatically"),
        ("AH624", "`Store::delete_user_search` supports removing one or all history rows, with a unit test covering both"),
    ];
    for (id, name) in ah {
        out.push(Feature { id: id.into(), area: "AH".into(), name: name.into(), new_in_this_pass: true });
    }
    let ai = [
        ("AI625", "Homepage aggregate (`GET /api/v1/home`) is cached in memory for 20s (and invalidated on reload), cutting ~640ms docs scan to ~1ms for repeat loads"),
        ("AI626", "AI SSE responses return immediately with TTFB near-zero: retrieval, live page fetching and LLM generation now run in a background task that pushes status events live instead of buffering before the stream starts"),
        ("AI627", "AI Overview streaming cache actually hits (fixed key mismatch `ov:10` vs `ov:11`); cached answers replay instantly with sources and followups"),
        ("AI628", "Faster AI retrieval: selected pages bounded 2–4, selection timeout capped 4s, live fetch timeout capped 3.5–4.5s and pages fetched concurrently, merged sources trimmed to configured max (3)"),
        ("AI629", "Config defaults tuned: `AI_AGENT_FETCH_TIMEOUT_MS` 3500ms, `AI_AGENT_SORT_TIMEOUT_SECS` 12s (documents `.env.example` too)"),
        ("AI630", "Minimal decorative SVG shapes layer behind the site (large rings, dashed orbit, arcs, triangles, plus sign, dots) with theme-aware stroke color"),
        ("AI631", "Removed all glossy/rectangle card effects globally: no gradients, inset highlights, specular sheen, hover lift or shadows on cards/boxes/buttons; surfaces are transparent hairline glass with backdrop blur"),
    ];
    for (id, name) in ai {
        out.push(Feature { id: id.into(), area: "AI".into(), name: name.into(), new_in_this_pass: true });
    }
    let aj = [
        ("AJ632", "Result cards are transparent rounded glass (22px) with a hairline border and no sheen/hover lift"),
        ("AJ633", "AI column boxes (AI card, related sites/news, source cards) use the same transparent hairline glass"),
        ("AJ634", "Topbar and search box are frosted transparent glass; focus only changes border color"),
        ("AJ635", "Section tabs are transparent with a hairline underline and glass active pill"),
        ("AJ636", "Buttons are transparent glass pills with no solid fill or gloss; primary/search actions use a light accent tint"),
        ("AJ637", "Home cards, stat cards, site tiles, suggest/auth/panel surfaces use flat transparent glass with no hover movement"),
        ("AJ638", "Home brand mark is a transparent glass circle, wordmark is solid brand color (no text gradient), chart bars are flat translucent accent, favicons round"),
        ("AJ639", "Dark/light glass variables retuned for contrast over the background shapes, removing the old liquid specular highlights"),
    ];
    for (id, name) in aj {
        out.push(Feature { id: id.into(), area: "AJ".into(), name: name.into(), new_in_this_pass: true });
    }
    let ak = [
        ("AK640", "Search input direction is explicit: in RTL the placeholder and typing start from the right (and LTR from the left), on home, topbar and AI chat"),
        ("AK641", "All pages (results, AI Mode, auth, about, suggest) use transparent page backgrounds so the minimal background shapes are visible everywhere"),
        ("AK642", "Results page topbar is now its own floating transparent glass box with rounded corners and page margins"),
        ("AK643", "Results page section tabs are a separate floating transparent glass box below the topbar box"),
        ("AK644", "Results layout rebalanced: AI column narrowed to 34% on X and stretched to viewport height on Y (sticky), while web results get the wider column"),
        ("AK645", "AI column sources render as a vertical stack of taller glass cards for readability inside the narrower column"),
        ("AK646", "Shared `PageHero` (glass circle mark + brand-colored title + subtitle) gives About, sign in/up and Suggest pages a home-like but distinct header"),
        ("AK647", "AI Mode chat page restyled like home: floating glass sidebar and top bar, centered circular welcome mark, 2-column glass suggestion cards"),
        ("AK648", "AI Mode messages use glass cards (assistant bubble + accent-tinted user bubble) and a rounded glass composer"),
        ("AK649", "Responsive resets keep the narrower/taller AI column usable: sticky height resets and AI stacks above results below 900px"),
    ];
    for (id, name) in ak {
        out.push(Feature { id: id.into(), area: "AK".into(), name: name.into(), new_in_this_pass: true });
    }
    let al = [
        ("AL650", "Whole site scaled down 7% (`html { zoom: .93 }`) for a denser layout"),
        ("AL651", "No sticky/fixed content while scrolling: topbar and results AI column are in normal flow again"),
        ("AL652", "Topbar and section tabs sit closer together as two compact minimal glass boxes and scroll away together (no gap/black strip above)"),
        ("AL653", "Fixed AI column layout bug: removed forced flex height/min-height/overflow that caused sources and related boxes to overlap or clip"),
        ("AL654", "Did-you-mean banner restyled as a clear aligned glass box with a pill-styled suggestion button"),
        ("AL655", "Search history/suggestion/account dropdown menus are now nearly opaque (`--menu-bg` .97) with a stronger border and shadow for readability"),
        ("AL656", "Crawl suggestion agent rebuilt: user-suggest URLs are claimed first in the next crawl tick (up to 3) and processed immediately after submission"),
        ("AL657", "User-suggested URLs now upsert correctly for new sites, new pages on indexed sites, and already-known URLs (previously known domains were rejected)"),
        ("AL658", "New `crawl_suggestions` table + `GET /api/v1/suggest-site` returns each user's recent suggestions with live queue status (queued/in_progress/crawled/failed); startup hygiene never drops user-suggest rows"),
        ("AL659", "Suggest-site page rebuilt with live status list (auto-refresh every 4s), status badges, auto-crawl-off warning, and immediate refresh after submit"),
    ];
    for (id, name) in al {
        out.push(Feature { id: id.into(), area: "AL".into(), name: name.into(), new_in_this_pass: true });
    }
    let am = [
        ("AM660", "Home footer sits directly under the content (removed flex push-to-bottom gap) and uses tighter padding/link spacing"),
        ("AM661", "Results page bottom padding and footer spacing reduced so the footer is compact and close to the results"),
        ("AM662", "Topbar is flush with the top edge with no margin strip/gap above it (rounded bottom corners only)"),
        ("AM663", "Crawl tick persistence is light: compact single-line docs.json write plus incremental SQLite upsert of only changed docs (no full docs-table rewrite per tick)"),
        ("AM664", "Auto-crawl skips heavy outlink frontier seeding while pending queue >= 150 or when a user suggestion is waiting"),
        ("AM665", "Crawl-suggestion agent processes submitted URLs within seconds (verified ~4s queued→crawled) and indexes them for search immediately"),
        ("AM666", "Char n-gram semantic index bounded to title/headings/meta + first 1200 body chars per doc (huge build time and RSS reduction)"),
        ("AM667", "Association learning bounded to the first 2500 body chars and topic profiles to 1500 chars per doc"),
        ("AM668", "Index rebuild tokenizes each field once and reuses tokens for postings, field lengths and phrase checks; sentence passages capped to the first 4000 body chars"),
        ("AM669", "Duplicate full store sync removed from the crawl tick; save_docs split into write_docs_json + sync_store helpers"),
    ];
    for (id, name) in am {
        out.push(Feature { id: id.into(), area: "AM".into(), name: name.into(), new_in_this_pass: true });
    }
    let an = [
        ("AN670", "Ambient background glow drawn on a fixed inverse-zoomed layer so it reaches the true viewport bottom with html zoom and leaves no dark strip"),
        ("AN671", "Background shapes layer sized to the full viewport as well, staying attached to the bottom of the page/footer while loading"),
        ("AN672", "AI Overview story 'More' button expands remaining paragraphs with a smooth animated height + fade + slide-down transition"),
        ("AN673", "Extra answer paragraphs render in a collapsible block below the lead paragraph so the answer grows and pushes content below smoothly"),
        ("AN674", "Expand toggle switches label between بیشتر/More and کمتر/Less with a rotating chevron icon"),
        ("AN675", "AI Overview card exposes expanded state and keeps related sites/news boxes flowing down smoothly as the answer opens"),
        ("AN676", "Expand/collapse control stays keyboard-accessible with localized aria-labels and inline follow-up chat preserved"),
        ("AN677", "Root layering keeps the fixed ambient layer behind transparent app pages and beneath the background shapes"),
        ("AN678", "Expanded AI answer text is rendered from markdown per paragraph slice, preserving the lead summary while revealing the rest"),
        ("AN679", "Animation respects the flat transparent glass styling with no gradients/shadows added to the new surfaces"),
    ];
    for (id, name) in an {
        out.push(Feature { id: id.into(), area: "AN".into(), name: name.into(), new_in_this_pass: true });
    }
    let ao = [
        ("AO680", "AI-independent search quality: intent detection now reads the raw query (including چیست/چطور question words dropped from scoring terms) so single-word definition/how-to questions are not misclassified as navigational"),
        ("AO681", "Definition intent reranking: pages whose title names the subject and whose lead contains definitional cues get strong boosts; commercial/news/noisy titles without a definition are demoted"),
        ("AO682", "How-to/tutorial intent reranking: title/heading/URL tutorial markers (آموزش، راهنما، دوره، tutorial، guide، learn) and subject-titled tutorial pages rank above pages that merely mention the words"),
        ("AO683", "Transactional intent reranking strengthened: price/buy/discount markers get larger title/heading/URL-weighted boosts instead of a flat 0.12 tie-break"),
        ("AO684", "Zero-result typo recovery in the search API: when the raw query returns nothing and a bounded edit-distance correction exists, the corrected query is executed automatically"),
        ("AO685", "Typo-recovered queries also recompute scoring terms so snippets/highlights match the corrected results, and surface did_you_mean for the conversation"),
        ("AO686", "Search stays fully deterministic and offline with all AI agents disabled: every new relevance layer lives in Index::search"),
        ("AO687", "Regression tests cover definition-question ranking, how-to ranking, raw-query intent detection, and braced typo fallback compatibility"),
        ("AO688", "Collapse ('کمتر') button fixed: auto width with padding and nowrap so its label/chevron are not clipped by the old 34px circle, and correct upward chevron when expanded"),
        ("AO689", "Expand/collapse control keeps its full clickable area matching its visible pill in RTL and LTR"),
    ];
    for (id, name) in ao {
        out.push(Feature { id: id.into(), area: "AO".into(), name: name.into(), new_in_this_pass: true });
    }
    let ap = [
        ("AP690", "Crawler scale-up: role-split pool raised from 20 to 64 concurrent workers in the AP pass (later raised to 500 in the AQ Wave-500 pass)"),
        ("AP691", "Auto-crawl cadence raised: default interval 10s and batch equals the full worker pool instead of 4 URLs/min, with user-suggested URLs still claimed first"),
        ("AP692", "Persistent Persian seed frontier seeds/persian-sites.txt + persian-sites-extra.txt + persian-sites-more.txt (9,508 .ir/Persian candidates from curated lists, Wikidata and discovered outlinks) auto-refills the crawl queue when it runs low"),
        ("AP693", "Seed and internal-page candidates are prioritized for Persian/.ir domains, demand gaps, domain productivity and round-robin per-domain caps"),
        ("AP694", "Memory cap: fetched/stored document bodies truncated to MAX_DOC_BODY_CHARS (6,000) instead of 100,000, applied both at extraction and index load"),
        ("AP695", "Memory cap: stored outbound links truncated to MAX_DOC_OUTLINKS (120) per document, cutting docs.json/SQLite bloat from 121MB of links"),
        ("AP696", "Memory cap: HTTP responses truncated before HTML parsing (later streamed with a 1MB chunked cap in AQ719) so huge pages cannot spike RSS"),
        ("AP697", "glibc malloc_trim(0) after each index swap/tick returns freed arenas to the OS, keeping the 24/7 server RSS inside the 4GB budget"),
        ("AP698", "SQLite WAL checkpoint switched to TRUNCATE after each crawl model save so the WAL does not grow into hundreds of MB"),
        ("AP699", "robots.txt fetch bounded to 1.8s and treated as no rules on timeout, so a slow robots.txt never stalls a worker or causes false page timeouts"),
        ("AP700", "Crawl failure reasons persisted in crawl_queue.last_error (with lightweight migration) for diagnostics and smart retry decisions"),
        ("AP701", "Transient failures (timeouts, connection reset, 5xx/429, rate limits, DNS) are automatically requeued once at 0.9x priority, while dead/blocked/duplicate/low-value pages stay failed"),
        ("AP702", "Auto-crawl batch uses the same crawler::http_client() as the standalone crawler with a 12s client / 15s task budget, eliminating the divergent client config that failed live sites"),
        ("AP703", "Continue-chat seeding: POST /api/v1/ai/threads accepts optional messages[] (role/content/sources) and auto-derives a title, creating a thread already containing the original question + AI Overview answer"),
        ("AP704", "Results-page «ادامه در AI Mode» seeds an AI Mode thread from the current AI Overview answer and sources instead of opening a fresh chat"),
        ("AP705", "Inline follow-up chat in the expanded AI Overview seeds the same thread and sends the follow-up inside it"),
        ("AP706", "AI Mode thread boot handles /ai?thread=<id>&q=<follow-up>: opens the seeded thread first, then sends the follow-up in that same thread"),
        ("AP707", "Continue-chat falls back gracefully to a normal /ai?q= entry if thread seeding fails"),
        ("AP708", "Crawl queue batch seed inserts run in one SQLite transaction and preserve existing queue state via INSERT OR IGNORE; seed file changes are detected by size+mtime signature and loaded automatically"),
        ("AP709", "Tests cover transient-only retry logic, attempt limits, config defaults, and expanded feature catalog"),
        ("AP710", "HTTP client switched from rustls to native-tls/OpenSSL so Persian sites using legacy CBC TLS cipher suites (unsupported by rustls) are crawled successfully instead of failing with 'error sending request'"),
        ("AP711", "Crawler accepts self-signed and hostname-mismatched TLS certificates (only public HTML is parsed), unlocking many university journal and municipal subdomains; detailed TLS error chains are captured in crawl_queue.last_error"),
    ];
    for (id, name) in ap {
        out.push(Feature { id: id.into(), area: "AP".into(), name: name.into(), new_in_this_pass: true });
    }
    let aq = [
        ("AQ712", "Wave-500 distinct-site claim: Store::queue_next_wave uses a SQL ROW_NUMBER() OVER (PARTITION BY domain) window to claim one URL per domain first, so a wave of 500 simultaneous requests reaches up to 500 different websites before touching a second page of any site (top-up cap 4 URLs per site per wave protects small hosts)"),
        ("AQ713", "New pure module src/wave.rs: site_key normalization plus wave_order round-robin site interleaving that maximizes distinct sites in the initial in-flight window and keeps same-site pages in later rounds without dropping items"),
        ("AQ714", "Default crawler pool raised to 500 concurrent async workers (150 new-site / 250 main-section / 100 misc-page, env clamp 1024; CRAWLER_WORKERS scales a 30/50/20 split) and auto-crawl batch clamp raised to 1024"),
        ("AQ715", "Sliding-window dispatcher: auto_crawl_tick keeps up to wave_lanes=500 requests in flight and immediately spawns the next queued job whenever any fetch completes, eliminating barrier/head-of-line blocking by slow Persian hosts"),
        ("AQ716", "Immediate page-by-page recursion: crawler::discover_frontier_links extracts same-host unindexed links from every accepted page (junk/tag/utility/asset/query traps filtered) and queues them as page jobs at depth+1, with main-section and news paths prioritized"),
        ("AQ717", "New external host discovery from every fetched page: up to 4 unseen crawlable external hosts per page are queued as homepage jobs (high priority for .ir) so crawling expands across the Persian web continuously instead of waiting for seed refills"),
        ("AQ718", "Generic transactional Store::queue_enqueue_many inserts discovered page/host rows with explicit depth/priority/source; discovery is bounded to 4,000 rows per tick with an 80,000 pending frontier soft cap"),
        ("AQ719", "Streaming HTTP body reader crawler::read_body_limited reads response chunks and stops at MAX_RESPONSE_BYTES (1,000,000) instead of buffering the full response; extracted bodies are truncated to 6,000 chars inside the crawler before 500 results are held in memory"),
        ("AQ720", "HTTP client tuned for 500 concurrent sites: async hickory-dns resolver (no 500 blocking getaddrinfo threads), 18s request timeout, 8s connect timeout, pool_max_idle_per_host(1), 30s idle timeout and TCP_NODELAY; auto-crawl task budget 22s"),
        ("AQ721", "Tests cover Wave-500 distinct-domain claiming (including top-up when fewer sites exist), wave_order distinct-site windowing, site_key normalization and deep-page/external-host discovery filtering"),
        ("AQ722", "Site served on port 80 through a persistent Docker socat proxy forwarding to the unprivileged Begard process on 127.0.0.1:5000 (port <1024 cannot be bound directly by uid 1000)"),
        ("AQ723", "Crash/restart recovery: Store::queue_reset_in_progress returns rows left in_progress by an interrupted crawl cycle to pending at the start of every auto-crawl tick, so no frontier URL is stranded"),
        ("AQ724", "Seeding quotas bounded for the 500-worker pool (new-site 50-900, main-section 80-1200, misc 40-600 per tick) and transient retry widened to attempts<4 with up to 500 requeues/tick so slow/failed sites recover without flooding the queue"),
        ("AQ725", "Congestion-adaptive Wave-500 dispatch (wave::AdaptiveWindow): an AIMD in-flight window starts at 32, ramps by +8 every 8 healthy completions toward the 500-lane ceiling, and backs off 25% on connect timeouts so constrained home links/NATs still index reliably; the window persists across ticks and is exposed as adaptive_window in /api/v1/crawler"),
        ("AQ726", "Chunked discovery flush: discovered page/new-host rows are enqueued in batches of 128 while the wave is still in flight (bounded to 4,000 rows/tick and the 80,000 frontier soft cap), so page-by-page recursion starts before all 500 URLs finish"),
        ("AQ727", "Persian-web focused discovery & page priority: immediate internal page links rank 1350-1660 (above 1000-1200 seeds) so deep pages are claimed in the next wave, new external hosts are limited to .ir plus a curated list of major Persian sites on global TLDs (rejecting foreign widgets/social/CDN hosts), and new .ir hosts rank 2600"),
        ("AQ728", "AI reliability: transparent 429/503 retry honoring Retry-After or the provider's 'reset after Ns' message (up to 2 retries), natural extractive fallback without scaffold headers/footers when the LLM is truly unavailable, and punctuation-only chat messages get a clarification reply instead of repeating the previous answer"),
    ];
    for (id, name) in aq {
        out.push(Feature { id: id.into(), area: "AQ".into(), name: name.into(), new_in_this_pass: true });
    }
    let ar = [
        ("AR729", "Full crawl-management control plane module crawl_admin.rs: persisted CrawlControl JSON (crawl_control_v1) in crawl_meta with pause, auto_enabled, tick interval, batch, window override, max pending, max discovery rows, recrawl and follow-discovery switches, plus allow/block domain lists"),
        ("AR730", "Partial CrawlControlPatch updates with normalization/clamping (interval 5..86400s, batch <=1024, window <=4096, discovery rows <=20000) and domain-pattern cleanup (lowercase, scheme/path/wildcard/www stripped, deduped)"),
        ("AR731", "Allow/block domain policy with exact + subdomain matching and block precedence, enforced inside SQL queue claims so filtered rows are never claimed and cannot starve a wave (policy_where in store.rs)"),
        ("AR732", "Admin URL ingestion parser: free-form whitespace/comma/newline input, bare domains get https://, http(s)-only, SSRF/private/local host rejection, canonicalization, dedupe and human-readable skip reasons"),
        ("AR733", "Store frontier explorer queue_search with status/source/domain/text filters, sort by priority/updated/attempts/url/domain, count + pagination, returning full QueueRow (url, domain, depth, priority, status, attempts, source, updated_at, last_error)"),
        ("AR734", "Store admin queue actions: queue_admin_add (insert or reactivate keeping in-progress rows), requeue single URL, boost delta, set priority, set depth, delete single URL, delete/requeue by domain/subdomains, clear by status, reset in-progress and drop already-indexed domains"),
        ("AR735", "Crawl audit log table crawl_audit (timestamp, actor, action, detail) recording control changes, queue actions, ticks, purges and suggestions from web panel, CLI and TUI with recent-entry listing"),
        ("AR736", "Admin REST API under /api/v1/admin/crawl/*: status aggregate (control, effective flags, counts, status/source breakdown, top domains, failures, domains productivity, audit, suggestions, HTTP cache, seen URLs, docs, vocabulary, workers, RSS), queue search, add, action, control patch, tick, export, audit and purge-domain"),
        ("AR737", "Live admin control wiring: start_auto_crawler polls every second against persisted CrawlControl so pause/resume, auto on/off, interval and batch take effect without restart; tick honors window_override, max_pending, recrawl_enabled and follow_discovery/max_discovery_rows"),
        ("AR738", "Force tick endpoint/action that overrides admin pause (409 when paused without force), with effective batch = request batch, then control batch, then worker pool; writes audit entry with resulting report message"),
        ("AR739", "Queue export endpoint/command as filtered CSV (proper quoting) or JSON with Content-Disposition download from the admin panel"),
        ("AR740", "Purge-domain admin endpoint/CLI/TUI: removes a domain (and subdomains) from the frontier queue and/or rewrites docs.json, SQLite docs mirror and in-memory index under the crawl lock, invalidating the homepage cache"),
        ("AR741", "Optional shared-secret admin gate: BEGARD_ADMIN_TOKEN checked via X-Admin-Token header or ?token= query for /api/v1/admin/* requests, open when unset"),
        ("AR742", "CLI crawl-admin (alias admin) with subcommands: status, queue, add (--file/--priority/--depth/--source/--no-requeue), requeue/retry, boost, delete, set-depth, delete-domain, requeue-domain, purge-domain, retry-failed, clear-failed, clear-crawled, reset-in-progress, drop-indexed, pause, resume, control (interval/batch/window/max-pending/max-discovery/auto/paused/recrawl/follow/allow/block), audit, export and tick (HTTP to a live server with optional --token/--force/--batch)"),
        ("AR743", "Tabbed ratatui crawl console begard-tui rewritten: Dashboard (frontier counts, control summary, status/source breakdown, top domains, failures, audit, server ping), Queue explorer (filters, add URLs, requeue, boost, delete, delete-domain, retry/clear failed, clear crawled, reset in-progress, drop indexed), Controls editor (dirty tracking, arrows/Enter, save/revert), Domains (productivity list, purge queue or queue+index), Audit/Suggestions and corpus Search"),
        ("AR744", "TUI live server integration: background ping of /api/v1/crawler (online state, adaptive window, cycles, pending) and threaded async tick trigger (normal or forced) with status line; periodic refresh every 0.9s while running"),
        ("AR745", "React admin web panel at /admin/crawl (also /admin), reachable only by its private URL: live auto-refreshing status cards (pending/in-progress/crawled/failed, docs, active window, RSS, HTTP cache), pause/resume, auto toggle, tick/force tick, export"),
        ("AR746", "Admin panel Frontier tab: add-URLs box with priority/depth/source/immediate-tick options, status/source/domain/text/sort filters, paginated table, row select checkboxes with bulk requeue/boost/delete, row actions, reset in-progress, drop indexed, CSV/JSON export"),
        ("AR747", "Admin panel Controls tab: editable paused/auto/recrawl/follow-discovery toggles, interval, batch, window override, max pending, max discovery rows, allow/block domain lists, save-and-apply-live and revert; Domains tab with requeue, queue-only delete and full purge; Audit & Suggestions tab"),
        ("AR748", "Admin panel glass styling matching the site's flat transparent hairline-glass look with status pills, responsive tables, Persian-first labels and English fallback; feature catalog section AR and tests for control persistence, patch semantics, domain policy, URL parsing, queue search/actions, audit log and DB-level allow/block claims"),
        ("AR749", "Password-protected admin: /admin, /admin/crawl and /api/v1/admin/* require the admin password (default 26mio, override with BEGARD_ADMIN_PASSWORD) via HTTP Basic auth (browser prompt, same-origin fetch reuses credentials), X-Admin-Token header, or ?token= query; 401 responses carry WWW-Authenticate and a Persian/English hint page; CLI tick and TUI tick send the default password automatically"),
        ("AR750", "Admin panel is unlisted: no public page (home, results, AI, about, footer, top bar or menus) links to /admin or /admin/crawl; crawl management is reachable only by typing the private admin URL and entering the admin password"),
    ];
    for (id, name) in ar {
        out.push(Feature { id: id.into(), area: "AR".into(), name: name.into(), new_in_this_pass: true });
    }
    let az = [
        ("AS751", "Refined default color palette: cool paper neutrals (#fbfbfd surface, slate ink) with an indigo/lapis accent (#5b54d6) and teal/peach ambient glow, replacing the old amber/brown default; dark theme neutral indigo-tinted surfaces with accent-derived brand colors via color-mix"),
        ("AS752", "Harmonized accent swatches (Indigo default, Blue, Rose, Emerald) in Settings with updated CSS variables, soft tints and localStorage migration normalizing legacy 'amber' to Indigo; home/logo/AI cards inherit the new palette automatically"),
        ("AS753", "web_discovery.rs module built on the keyless Rust ddgs crate (no API keys, accounts or paid quota): DiscoveryConfig reads DISCOVERY_INTERVAL_SECS (600), DISCOVERY_DAILY_LIMIT (90), DISCOVERY_RESULTS (10), DISCOVERY_TIMEOUT_SECS (25) and DISCOVERY_BACKEND, and .env is reloaded each cycle so edits apply without restart"),
        ("AS754", "Keyless discovery query planner: under-served user gap queries first (recent searches with few hits), then popular searches, then 54 curated Persian topics, rotating by a persisted cursor so repeated runs keep discovering new corners of the web"),
        ("AS755", "Web discovery result filtering and dedupe: http(s)-only, crawlable non-junk/SSRF-safe hosts, admin allow/block domain policy, asset/trap/utility path rejection, URL canonicalization (strip fragments/www/trailing slash/tracking params) and per-response dedupe"),
        ("AS756", "Keyless backend fallback chain (ddgs TextBackend): auto = Yandex (fast/reliable for Persian) -> Yahoo -> Brave -> Startpage -> Mojeek -> Wikipedia -> Grokipedia -> DuckDuckGo HTML/Lite/Instant Answer, with 12s per-call and overall timeout, explicit single-engine choice, and google/all backends rejected by validation (never Google, never any paid API)"),
        ("AS757", "Discovery throttling and daily query cap persisted under fresh discovery_* crawl_meta keys (last attempt, quota day/used, query cursor, totals, last query/error); begin/finish/status helpers; legacy persisted google_enabled control still loads via serde alias and maps to discovery_enabled"),
        ("AS758", "Server integration: background auto-crawler loop polls discovery_enabled every 5s and runs keyless web search in a separate task (never blocking the 500-lane wave); accepted URLs queued via queue_admin_add as source 'web-discovery' at priority 1800 for the regular crawl/extract/index pipeline; manual force run ignores interval, pause and toggle but keeps the daily quota; audit-logged"),
        ("AS759", "Admin panel keyless web-search discovery card (no API-key fields): live on/off switch, Run discovery now button, backend/quota/interval/last-query/last-run/totals/last-error status, Crawler controls checkbox and Quick control row; admin APIs expose status.discovery and POST /api/v1/admin/crawl/discovery/run"),
        ("AS760", "CLI/TUI/config + Python parity: crawl-admin control --discovery on|off, crawl-admin discovery [--run] [--server] [--token] [--json], TUI discovery_enabled control, DISCOVERY_* .env.example block, persisted discovery_enabled (default off) in CrawlControl/CrawlControlPatch, plus Python web_discovery.py (ddgs package, same planner/filter/quota) wired into crawler_first.py/crawler.py behind DISCOVERY_ENABLED=1 with requirements.txt dependency"),
    ];
    for (id, name) in az {
        out.push(Feature { id: id.into(), area: "AS".into(), name: name.into(), new_in_this_pass: true });
    }

    let at = [
        ("AT761", "AI sorting relevance assessment: ai_sort::build_sort_messages exposes optional external_web_search(query) tool and asks the model to judge first-page relevance; SortAssessment adds page_relevant, search_query and reason fields; tolerant parse_assessment handles tool actions, wrapper keys, zero-based indices, URLs and nested arguments while remaining backward compatible with plain {\"order\":[...]} responses"),
        ("AT762", "Deterministic relevance fallback ai_sort::heuristic_relevance flags off-topic first pages when the model is unavailable or omits page_relevant (single-term queries need a title/domain/URL match; multi-term queries need half the subject tokens or strong snippet consensus); assess_candidates returns assessment + LLM flag + error"),
        ("AT763", "Relevance-triggered external web-search rescue (search_rescue.rs): when AI sorting marks local results irrelevant (or local search has zero hits), server calls keyless web_discovery::search_web (ddgs, no Google/API keys) with the model's search_query hint or operator-stripped query; explicit site:/domain:/host: queries are never escalated"),
        ("AT764", "Rescue result selection: search_rescue::pick_unindexed skips already-indexed URLs, prefers one page per domain for broad coverage, then fills remaining slots from ddgs order up to AI_AGENT_RESCUE_MAX_PAGES"),
        ("AT765", "Concurrent rescue crawling: crawler::http_client + crawler::crawl_url fetch selected pages concurrently with per-page AI_AGENT_RESCUE_TIMEOUT_SECS timeout; empty/duplicate pages dropped; failed URLs queued in the crawl frontier as web-discovery source at priority 1800 for background retry"),
        ("AT766", "Incremental live indexing: Index::add_docs appends brand-new documents without a full ~16k-doc rebuild, updating postings, field lengths, n-gram semantic layer, sentences, title phrases, host labels, topics, quality/date/low-value flags and authority; duplicate URLs and empty docs are skipped; extracted doc_domain_topic helper"),
        ("AT767", "Race-safe persistence: AppState.persist_lock serializes docs.json writes and index swaps across auto-crawl ticks, reload, manual crawl/index-site, purge and rescue; streaming write_docs_json avoids cloning the corpus; auto-crawl merges rescue additions missing from its older snapshot via search_rescue::missing_docs and upserts only changed + merged docs; failed/empty rescue pages queued"),
        ("AT768", "run_search rescue loop: zero-hit searches and AI-sort negative verdicts trigger at most one rescue round, re-run local search over the refreshed index, re-run AI sorting over the new results, and return SearchOut.web_rescue metadata (used, query, external_results, attempted, indexed, queued, sources, error, skipped, took_ms); AI-sort cache key bumped to sort:v2 with full assessment serialization"),
        ("AT769", "Configuration and docs: AiConfig adds rescue (AI_AGENT_RESCUE_ENABLED, default true), rescue_max_pages (AI_AGENT_RESCUE_MAX_PAGES, default 6) and rescue_timeout_secs (AI_AGENT_RESCUE_TIMEOUT_SECS, default 10), exposed in public_info and documented in .env.example"),
        ("AT770", "Results page rescue notice: React SearchOut type adds WebRescueOut; Results renders a glass status banner (Persian/English) when keyless external search rescued an irrelevant/empty page, showing the indexed page count/query or failure/no-new-pages state; tests for sort relevance parsing, heuristic relevance, rescue query/selection/merge helpers and incremental add_docs"),
    ];
    for (id, name) in at {
        out.push(Feature { id: id.into(), area: "AT".into(), name: name.into(), new_in_this_pass: true });
    }

    let au = [
        ("AU771", "Live feedback widget on the results page: Persian-first question «از نتایج راضی بودید؟» / «Were you satisfied with the results?» with Like and Dislike pill buttons (thumbUp/thumbDown icons), sending/thanks/error states, pending labels, accessible status/alert roles and mobile wrapping; shown on all/news sections including empty result pages"),
        ("AU772", "CSV user log: append-only <data>/live_feedback.csv with header timestamp,user_key,query,vote,page,section,result_count,results,external_query,external_results,crawler_added,attempted,indexed,improved,agent_used_llm,agent_page_relevant,error,took_ms; ISO-8601 UTC timestamps, account/guest identity keys, RFC-4180 quoting (newlines flattened), single header write, feedback mutex serialization; GET /api/v1/live-feedback returns the caller's recent rows newest-first with total"),
        ("AU773", "Like flow: POST /api/v1/live-feedback with vote=like logs query/vote metadata immediately to the CSV user log without external search or agent work, returns refresh=false, and leaves the page in place with a thank-you state"),
        ("AU774", "Dislike flow: POST /api/v1/live-feedback with vote=dislike captures the displayed result snapshot (rank/title/url/domain, client-sent and sanitized, or reconstructed from the local top 10 when omitted) and writes it as JSON in the CSV results column alongside the vote; response includes external query/results, crawler_added, attempted, indexed, improved, agent flags, sources, error and took_ms"),
        ("AU775", "Top-20 crawler database ingestion on dislike: keyless ddgs external search (web_discovery::search_web, 20 results, no Google/API keys) feeds up to 20 top results into crawl_queue via queue_admin_add with source live-feedback and priority 2300 (existing rows boosted with queue_set_priority); successes and already-indexed URLs marked crawled, failed picks requeued pending for background retry"),
        ("AU776", "Immediate indexing and persistence: unindexed top results crawl concurrently via crawler::crawl_url with the rescue timeout, empty/failed pages recorded, fresh docs appended incrementally through Index::add_docs, docs.json streamed + SQLite upserted under persist_lock (race-safe with auto-crawl merge), homepage cache invalidated and audit_log records actor live-feedback"),
        ("AU777", "Agent improvement pass: improve_search_with_agent clears the per-query rescue cooldown, rebuilds up to 50 refreshed local candidates and asks the AI sorting agent (ai_sort::assess_candidates, LLM with deterministic fallback) to improve the ordering; full SortAssessment cached under sort:v2 (model + query + FNV URL hash) so the refreshed page applies it immediately, returning improved/used_llm/page_relevant/error"),
        ("AU778", "One-refresh UX: dislike sets a one-shot sessionStorage boost marker and calls window.location.reload() once after the API response; the reloaded results request sends ai_sort=1 even when the saved AI sorting preference is off (consuming the cached agent ordering), shows a glass feedback-boost status banner, then clears the marker on consumption"),
        ("AU779", "Pure module src/live_feedback.rs: FeedbackRecord, FeedbackResultItem, LiveFeedbackOut, url_key, clean_text, sanitize_results (max 50, dedupe by normalized URL, whitespace collapse, truncation, domain fallback, rank fill), iso8601_utc, csv_escape/record_to_csv_line/parse_csv_line/append_record/read_rows/recent_user_rows and external_search_query (operator stripping with site/domain value fallback)"),
        ("AU780", "Wiring, tests and catalog: routes POST/GET /api/v1/live-feedback, AppState feedback_lock, Store::delete_ai_cache, shared sort candidate/cache-key helpers reused by run_search, React LiveFeedbackOut type + widget + CSS glass styles, feature catalog section AU (total 780), unit tests for CSV roundtrip/escaping, ISO timestamps, like-vs-dislike results logging, result sanitization and external-query cleanup"),
    ];
    for (id, name) in au {
        out.push(Feature { id: id.into(), area: "AU".into(), name: name.into(), new_in_this_pass: true });
    }

    let av = [
        ("AV781", "Strict deterministic Google-level quality gate (ai_sort::heuristic_quality / QualityReport): scores result count against AI_AGENT_RESCUE_MIN_RESULTS (default 5), subject-term coverage in title lead/site identity/URL (not incidental body/footer mentions), top-1 relevance, top-5 relevant ratio, strong-result count, domain diversity and a quality score bar; below-bar or sparse result pages always trigger external search + crawl/index rescue even if an LLM verdict was optimistic"),
        ("AV782", "Stricter LLM sorting rubric: build_sort_messages requires Google-level page relevance (top 1/3 directly about the subject, intent fit, at least 5 genuinely useful results, no spam/echo pages) and emits quality_ok; parse_assessment treats quality_ok:false as page_relevant:false and forces external_search action; heuristic_assessment provides deterministic order + relevance fallback"),
        ("AV783", "Larger external search supply: web_discovery defaults raised to 30 results per query (DEFAULT_RESULTS_PER_QUERY=30, MAX_RESULTS_PER_QUERY=30, DISCOVERY_RESULTS clamped to 1..=30) with 45s timeout (DISCOVERY_TIMEOUT_SECS default 45); rescue always requests at least 20–30 external results via max(rescue_max_pages, 20).min(30) regardless of lower DISCOVERY_RESULTS"),
        ("AV784", "Rescue crawl budget and crawler frontier supply: AI_AGENT_RESCUE_MAX_PAGES default 24 (clamp 1..=30) and AI_AGENT_RESCUE_TIMEOUT_SECS default 12 (clamp 3..=45); perform_web_rescue queues every selected external result (up to 24) into crawl_queue as source web-discovery priority 1800 (reactivating failed rows), crawls them concurrently, marks successful pages crawled and keeps failures pending; live feedback now requests 30 external results"),
        ("AV785", "Deterministic sorter fallback with all LLMs off: run_search and improve_search_with_agent no longer error when the search agent or AI sorting is disabled; they run heuristic_assessment + heuristic_quality + keyless external rescue with used_llm=false and a Persian/English error note; cache keys bumped to sort:v3, rescue cooldowns to rescue-cd:v2 and AI Overview prefix to ov:12:"),
        ("AV786", "AI answer external rescue when local evidence is sparse: retrieve_for_ai_live checks local retrieval sufficiency and candidate count (< rescue_min_results) and, unless explicit URLs were supplied or the query is cooling down, emits a rescuing SSE progress stage, runs perform_web_rescue, re-runs local retrieval and top-50 candidate building after new pages are indexed, or sets a cooldown when nothing was added"),
        ("AV787", "Unified background-agent registry (src/agents.rs): AgentSpec/AgentRunStatus/AgentView/AgentRegistry/specs cover crawler, discovery, result-sort, sorter and finder-helper (the chat/summary AI agent is intentionally separate) with shared enabled/interval/llm_optional/deterministic_fallback metadata; GET /api/v1/agents returns specs + live runs/last summary/last error, admin status includes agents, and all loops mark start/finish"),
        ("AV788", "Unified result-quality/sorting background agent: ResultAgentConfig (RESULT_AGENT_ENABLED default false, interval 180s, max_queries 3, weak_hits 3) with Store::weak_queries scanning recent low-hit queries, skipping site: operators and cooldown entries, running keyless rescue/crawl/index, audit-logging result-agent improvements and updating the shared registry; start_background_agents unifies all non-chat starters; admin force-run POST /api/v1/admin/agents/result-sort/run, CLI crawl-admin result-agent [--run] and top-level result-agent"),
        ("AV789", "AI cache clearing & rescue-banner removal: Store::clear_ai_cache/ai_cache_count, POST /api/v1/admin/crawl/cache/clear, CLI crawl-admin clear-cache / begard clear-cache, admin status ai_cache_rows and cache version bumps; Results page rescue status banner removed entirely, feedback-boost banner only uses out.ai_sorted and the model tag is .boost-tag; persisted ai_cache cleared on deploy"),
        ("AV790", "Optional-AI fallbacks for every agent + docs/tests: disabled finder-helper persists the preferred-model sorter/index-management suggestion deterministically without network, disabled sorter keeps translation/keyless topics rebuild fallback, result-sort runs with all LLMs off; CLI --result-agent/--no-result-agent, .env.example RESULT_AGENT_*/AI_AGENT_RESCUE_*/DISCOVERY_RESULTS=30 docs, feature section AV (total 790) and 204 passing Rust tests covering quality gate, rescue defaults, unified agent specs/registry and config defaults"),
    ];
    for (id, name) in av {
        out.push(Feature { id: id.into(), area: "AV".into(), name: name.into(), new_in_this_pass: true });
    }

    let aw = [
        ("AW791", "Deterministic multilingual Safe Search classifier (src/safe_search.rs): weighted Persian/English adult, porn, violence and immorality signals for domain, URL, title and body, thresholded classify_parts/classify_doc, bulk backfill and unit tests"),
        ("AW792", "Index-level Safe Search: Doc.unsafe_flag (serialized as unsafe, serde default false) with backfill on load, Index::search_safe filtering unsafe docs across search/suggest paths, Index::add_docs tags newly added docs via the classifier, docs_mut accessor, and unsafe-aware incremental add"),
        ("AW793", "SQLite persistence for unsafe tagging: docs.unsafe column + migration, load/sync/upsert field coverage, Store::mark_docs_unsafe, Store::sync_unsafe_flags, Store::unsafe_doc_count and startup sync so unsafe tags survive restarts and are queryable for admin counts"),
        ("AW794", "Admin Safe Search lock and live optional feature flags: CrawlControl/CrawlControlPatch safe_search_forced plus tri-state Option<bool> overrides for search_agent, ai_sort, web_fetch, rescue, sorter_agent, finder_helper_agent and result_agent; double_option_bool lets JSON null reset an override to the server startup default while omitted fields stay unchanged; persisted crawl_control_v1"),
        ("AW795", "Safe Search request resolution and public config: parse_safe_search_param, AppState::resolve_safe_search (admin forced on wins, otherwise user choice with default ON), SearchParams/SearchOut safe_search, safe local_search_pass/run_search, SSR results filtering, GET /api/v1/search-config, and /api/v1/ai/status + admin status/control effective flag + safe_search_forced + unsafe_docs snapshots"),
        ("AW796", "AI sorting Safe Search awareness: build_sort_messages_safe adds Safe Search rules and asks for unsafe_indices; parse_unsafe_indices accepts 1-based/0-based numbers, URLs and objects; detect_unsafe_candidates runs the classifier deterministically; heuristic_assessment_safe flags unsafe; assessments merge classifier flags, exclude unsafe candidates from safe orders, tag docs unsafe in the live index, docs.json and SQLite with safe-keyed sort:v4 caching and SortOut.unsafe_order"),
        ("AW797", "Safe Search in external discovery, rescue and AI answers: web_discovery::search_web passes ddgs SafeSearch On/Off and parse_results_safe drops classifier-unsafe results in safe mode, perform_web_rescue and live feedback propagate the effective Safe Search flag, ai_pipeline retrieve_with_safe and safe search functions filter unsafe docs, live fetch pages are screened with classify_parts, and AI Overview cache keys include safe/open (ov:13:)"),
        ("AW798", "Live background-agent flag polling with safe defaults: result-agent, sorter-agent and finder-helper loops always run and poll effective admin overrides every 5 seconds, chat/summary AI agent gating respects effective search_agent, background rescue uses default Safe Search ON, and every disabled agent keeps its deterministic fallback"),
        ("AW799", "Frontend Safe Search and admin settings: Settings search & AI Safe Search toggle (persisted prefs.safeSearch default true, disabled + locked hint when admin forced), safe_search sent on search/news/AI Overview/AI Mode/live-feedback requests, AiStatusProvider exposes safeSearchForced and effective agent flags with periodic refresh, admin overview Safe Search card + unsafe docs count, Controls tab forced Safe Search checkbox and tri-state optional AI flag selects, and /api/v1/home filters unsafe docs"),
        ("AW800", "CLI/TUI parity, tests and catalog: crawl-admin control --safe-search-forced on|off and tri-state --search-agent/--ai-sort/--web-fetch/--rescue/--sorter-agent/--finder-helper-agent/--result-agent on|off|default flags, print_control/TUI controls editor fields, seed fallback cleanup, feature catalog section AW (total 800) and Rust tests covering classifier, index filtering, store unsafe roundtrip, admin tri-state patches, AI-sort unsafe parsing/exclusion and external-result filtering"),
    ];
    for (id, name) in aw {
        out.push(Feature { id: id.into(), area: "AW".into(), name: name.into(), new_in_this_pass: true });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feature_catalog_has_over_200_new_entries() {
        let all = all_features();
        assert!(all.iter().filter(|f| f.new_in_this_pass).count() >= 200);
        assert!(all.iter().any(|f| f.name.contains("deep site crawler")));
        assert!(all.iter().filter(|f| f.area == "N").count() == 50);
        assert!(all.iter().any(|f| f.id == "N305" && f.name.contains("AI Overview")));
        assert!(all.len() >= 453);
        assert!(all.iter().filter(|f| f.area == "O").count() == 30);
        assert!(all.len() >= 431 + 22);
        assert!(all.iter().filter(|f| f.area == "P").count() >= 22);
        assert_eq!(all.iter().filter(|f| f.area == "V").count(), 26);
        assert!(all.iter().any(|f| f.id == "V469" && f.name.contains("20 workers")));
        assert!(all.iter().any(|f| f.id == "V477"));
        assert_eq!(all.iter().filter(|f| f.area == "W").count(), 25);
        assert!(all.iter().any(|f| f.id == "W480" && f.name.contains("search_begard")));
        assert!(all.iter().any(|f| f.id == "W490" && f.name.contains("RM3")));
        assert!(all.iter().any(|f| f.id == "W500" && f.name.contains("top_k")));
        assert!(all.iter().any(|f| f.id == "W502" && f.name.contains("15 lines")));
        assert_eq!(all.iter().filter(|f| f.area == "X").count(), 18);
        assert_eq!(all.iter().filter(|f| f.area == "Y").count(), 10);
        assert!(all.iter().any(|f| f.id == "X507" && f.name.contains("--search-agent")));
        assert!(all.iter().any(|f| f.id == "X508" && f.name.contains("--finder-helper-agent")));
        assert!(all.iter().any(|f| f.id == "Y525" && f.name.contains("is_news_doc")));
        assert_eq!(all.iter().filter(|f| f.area == "Z").count(), 29);
        assert!(all.iter().any(|f| f.id == "Z533" && f.name.contains("ai_pipeline")));
        assert!(all.iter().any(|f| f.id == "Z542" && f.name.contains("SSE")));
        assert!(all.iter().any(|f| f.id == "Z551" && f.name.contains("Definition/list")));
        assert_eq!(all.iter().filter(|f| f.area == "AA").count(), 10);
        assert!(all.iter().any(|f| f.id == "AA562" && f.name.contains("rank_features")));
        assert!(all.iter().any(|f| f.id == "AA567" && f.name.contains("gap_queries")));
        assert_eq!(all.iter().filter(|f| f.area == "AB").count(), 12);
        assert!(all.iter().any(|f| f.id == "AB572" && f.name.contains("web_fetch")));
        assert!(all.iter().any(|f| f.id == "AB574" && f.name.contains("SSE")));
        assert!(all.iter().any(|f| f.id == "AB578" && f.name.contains("mmr")));
        assert!(all.iter().any(|f| f.id == "AB581" && f.name.contains("stale_domains")));
        assert_eq!(all.iter().filter(|f| f.area == "AC").count(), 3);
        assert!(all.iter().any(|f| f.id == "AC584" && f.name.contains("مایکت")));
        assert_eq!(all.iter().filter(|f| f.area == "AD").count(), 8);
        assert!(all.iter().any(|f| f.id == "AD588" && f.name.contains("ai_sort")));
        assert_eq!(all.iter().filter(|f| f.area == "AE").count(), 7);
        assert_eq!(all.iter().filter(|f| f.area == "AF").count(), 7);
        assert_eq!(all.iter().filter(|f| f.area == "AG").count(), 8);
        assert_eq!(all.iter().filter(|f| f.area == "AH").count(), 8);
        assert_eq!(all.iter().filter(|f| f.area == "AI").count(), 7);
        assert_eq!(all.iter().filter(|f| f.area == "AJ").count(), 8);
        assert_eq!(all.iter().filter(|f| f.area == "AK").count(), 10);
        assert_eq!(all.iter().filter(|f| f.area == "AL").count(), 10);
        assert_eq!(all.iter().filter(|f| f.area == "AM").count(), 10);
        assert_eq!(all.iter().filter(|f| f.area == "AN").count(), 10);
        assert_eq!(all.iter().filter(|f| f.area == "AO").count(), 10);
        assert_eq!(all.iter().filter(|f| f.area == "AP").count(), 22);
        assert!(all.iter().any(|f| f.id == "AP690" && f.name.contains("64")));
        assert!(all.iter().any(|f| f.id == "AP694" && f.name.contains("6,000")));
        assert!(all.iter().any(|f| f.id == "AP703" && f.name.contains("Continue-chat")));
        assert!(all.iter().any(|f| f.id == "AP710" && f.name.contains("native-tls")));
        assert!(all.iter().any(|f| f.id == "AP711" && f.name.contains("self-signed")));
        assert_eq!(all.iter().filter(|f| f.area == "AQ").count(), 17);
        assert!(all.iter().any(|f| f.id == "AQ712" && f.name.contains("Wave-500")));
        assert!(all.iter().any(|f| f.id == "AQ716" && f.name.contains("page-by-page")));
        assert!(all.iter().any(|f| f.id == "AQ720" && f.name.contains("hickory-dns")));
        assert!(all.iter().any(|f| f.id == "AQ725" && f.name.contains("AdaptiveWindow")));
        assert_eq!(all.iter().filter(|f| f.area == "AR").count(), 22);
        assert!(all.iter().any(|f| f.id == "AR750" && f.name.contains("unlisted")));
        assert!(!all.iter().any(|f| f.id == "AR745" && f.name.contains("footer link")));
        assert!(all.iter().any(|f| f.id == "AR749" && f.name.contains("26mio")));
        assert!(all.iter().any(|f| f.id == "AR729" && f.name.contains("CrawlControl")));
        assert!(all.iter().any(|f| f.id == "AR736" && f.name.contains("/api/v1/admin/crawl")));
        assert!(all.iter().any(|f| f.id == "AR742" && f.name.contains("crawl-admin")));
        assert!(all.iter().any(|f| f.id == "AR743" && f.name.contains("begard-tui")));
        assert!(all.iter().any(|f| f.id == "AR745" && f.name.contains("/admin/crawl")));
        assert_eq!(all.iter().filter(|f| f.area == "AS").count(), 10);
        assert!(all.iter().any(|f| f.id == "AS751" && f.name.contains("palette")));
        assert!(all.iter().any(|f| f.id == "AS753" && f.name.contains("web_discovery")));
        assert!(all.iter().any(|f| f.id == "AS756" && f.name.contains("Yandex")));
        assert!(all.iter().any(|f| f.id == "AS753" && f.name.contains("ddgs")));
        assert!(all.iter().any(|f| f.id == "AS759" && f.name.contains("discovery/run")));
        assert!(all.iter().any(|f| f.id == "AS760" && f.name.contains("web_discovery.py")));
        assert!(all.iter().any(|f| f.id == "AS760" && f.name.contains("discovery_enabled")));
        assert_eq!(all.iter().filter(|f| f.area == "AT").count(), 10);
        assert!(all.iter().any(|f| f.id == "AT761" && f.name.contains("external_web_search")));
        assert!(all.iter().any(|f| f.id == "AT762" && f.name.contains("heuristic_relevance")));
        assert!(all.iter().any(|f| f.id == "AT763" && f.name.contains("search_rescue.rs")));
        assert!(all.iter().any(|f| f.id == "AT766" && f.name.contains("add_docs")));
        assert!(all.iter().any(|f| f.id == "AT768" && f.name.contains("web_rescue")));
        assert!(all.iter().any(|f| f.id == "AT770" && f.name.contains("WebRescueOut")));
        assert_eq!(all.iter().filter(|f| f.area == "AU").count(), 10);
        assert!(all.iter().any(|f| f.id == "AU771" && f.name.contains("از نتایج راضی بودید؟")));
        assert!(all.iter().any(|f| f.id == "AU772" && f.name.contains("live_feedback.csv")));
        assert!(all.iter().any(|f| f.id == "AU774" && f.name.contains("dislike")));
        assert!(all.iter().any(|f| f.id == "AU775" && f.name.contains("live-feedback")));
        assert!(all.iter().any(|f| f.id == "AU777" && f.name.contains("improve_search_with_agent")));
        assert!(all.iter().any(|f| f.id == "AU778" && f.name.contains("sessionStorage")));
        assert!(all.iter().any(|f| f.id == "AU779" && f.name.contains("live_feedback.rs")));
        assert!(all.iter().any(|f| f.id == "AU780" && f.name.contains("780")));
        assert_eq!(all.iter().filter(|f| f.area == "AV").count(), 10);
        assert!(all.iter().any(|f| f.id == "AV781" && f.name.contains("heuristic_quality")));
        assert!(all.iter().any(|f| f.id == "AV782" && f.name.contains("quality_ok")));
        assert!(all.iter().any(|f| f.id == "AV783" && f.name.contains("30")));
        assert!(all.iter().any(|f| f.id == "AV784" && f.name.contains("24")));
        assert!(all.iter().any(|f| f.id == "AV785" && f.name.contains("sort:v3")));
        assert!(all.iter().any(|f| f.id == "AV786" && f.name.contains("rescuing")));
        assert!(all.iter().any(|f| f.id == "AV787" && f.name.contains("agents.rs")));
        assert!(all.iter().any(|f| f.id == "AV788" && f.name.contains("result-sort")));
        assert!(all.iter().any(|f| f.id == "AV789" && f.name.contains("clear_ai_cache")));
        assert!(all.iter().any(|f| f.id == "AV790" && f.name.contains("790")));
        assert_eq!(all.iter().filter(|f| f.area == "AW").count(), 10);
        assert!(all.iter().any(|f| f.id == "AW791" && f.name.contains("safe_search.rs")));
        assert!(all.iter().any(|f| f.id == "AW794" && f.name.contains("safe_search_forced")));
        assert!(all.iter().any(|f| f.id == "AW796" && f.name.contains("unsafe_indices")));
        assert!(all.iter().any(|f| f.id == "AW797" && f.name.contains("ov:13:")));
        assert!(all.iter().any(|f| f.id == "AW800" && f.name.contains("800")));
        assert_eq!(all.len(), 800);
        assert!(all.len() >= 504);
    }
}
