# Begard v2 — Feature Catalog

Machine-readable registry: `GET /api/v1/features` (`src/features.rs`). This pass adds **219** documented, implemented features on top of **47** baseline capabilities (**266** total tracked entries).

Group keys: A extraction/fetching, R robots policy, U URL/link policy, S feeds/sitemaps, D near-duplicate, T storage/frontier, C crawler/deep indexer, P APIs/CLI, Q query operators, E existing baseline.

## A — Extraction & fetching (30)

- `N001` Anchor-text extraction for every outbound link
- `N002` rel attribute parsing on links (nofollow/sponsored/ugc)
- `N003` Navigational chrome detection for links inside nav/header/footer
- `N004` Link title attribute capture
- `N005` Order-preserving outbound link deduplication
- `N006` RSS feed autodiscovery from link rel=alternate
- `N007` Atom feed autodiscovery from link rel=alternate
- `N008` Canonical URL extraction from link rel=canonical
- `N009` Meta robots noindex detection
- `N010` Meta robots nofollow detection
- `N011` Googlebot/Bingbot robots meta recognition
- `N012` X-Robots-Tag response header noindex enforcement
- `N013` JSON-LD URL mining (article/item/breadcrumb URLs)
- `N014` og:title fallback when title is empty
- `N015` twitter:title fallback for titles
- `N016` og:description fallback for meta descriptions
- `N017` twitter:description fallback for meta descriptions
- `N018` pubdate/dc.date/itemprop datePublished/og:published_time extraction
- `N019` article:modified_time and og:updated_time fallback dates
- `N020` time[datetime] publication date extraction
- `N021` h4 heading extraction for deeper section context
- `N022` role=main main-content container recognition
- `N023` Language detection using title + headings + body combined
- `N024` xhtml content-type acceptance alongside text/html
- `N025` HTTP non-2xx status rejection with status code detail
- `N026` HTTP 429/503 rate-limit detection with Retry-After detail
- `N027` Same-host canonical URL collapse to avoid duplicate docs
- `N028` Response final-URL vs canonical URL tracking in fetch result
- `N029` Fetched-page content hash exposure for adaptive recrawl
- `N030` JSON-LD URL merging into discovered link list

## R — robots.txt policy (15)

- `N031` robots.txt user-agent group parser
- `N032` robots.txt specific-agent precedence over wildcard
- `N033` robots.txt Allow directive support
- `N034` robots.txt longest-match precedence
- `N035` robots.txt Allow-wins-tie semantics
- `N036` robots.txt wildcard * pattern matching
- `N037` robots.txt end-anchor pattern matching
- `N038` robots.txt Crawl-delay parsing in milliseconds
- `N039` robots.txt Request-rate parsing
- `N040` robots.txt Sitemap declaration collection
- `N041` robots.txt multi-group merging for same agent
- `N042` robots.txt 512 KiB parse-budget cap
- `N043` robots.txt 10-minute in-memory TTL cache
- `N044` robots.txt cache host-cap eviction at 2048 origins
- `N045` Crawl-site delay raised to robots Crawl-delay (max 10s)

## U — URL policy & link scoring (40)

- `N046` Tracking parameter classifier (utm/fbclid/gclid/msclkid/etc.)
- `N047` Extended tracking params (ref_url/campaign/igshid/spm/_ga)
- `N048` Query trap: replytocom comment loops
- `N049` Query trap: session-id parameters (phpsessid/sid/jsessionid)
- `N050` Query trap: share/print/amp output variants
- `N051` Query trap: cart actions and WC-AJAX
- `N052` Query trap: deep pagination beyond page 100
- `N053` Query trap: sort/orderby/filter/view layout variants
- `N054` Utility path filter: tag/tags archives
- `N055` Utility path filter: category/categories archives
- `N056` Utility path filter: author/authors archives
- `N057` Utility path filter: search results/login/signup/account
- `N058` Utility path filter: wp-admin/wp-login/wp-json/xmlrpc
- `N059` Utility path filter: feed/rss/atom endpoints
- `N060` Utility path filter: cart/checkout/profile
- `N061` Utility path filter: cdn-cgi/wp-content/wp-includes
- `N062` Asset extension filter (20+ image/font/archive/media/doc types)
- `N063` URL length trap detection (>600 chars)
- `N064` URL path-depth trap detection (>18 segments)
- `N065` Repeating path-segment n-gram trap detection
- `N066` Duplicate path n-gram trap detection
- `N067` Numeric ID chain trap detection
- `N068` Double-slash path trap detection
- `N069` Canonical URL duplicate-slash collapsing
- `N070` Canonical URL query sort + dedup normalization
- `N071` Canonical URL tracking parameter stripping
- `N072` Canonical URL fragment removal
- `N073` Canonical URL lowercase host and www stripping
- `N074` Path depth computation helper
- `N075` Article-like URL classifier (slug/date/numeric id)
- `N076` Section-hub URL classifier
- `N077` Anchor-text content-word scoring (Persian + English)
- `N078` Anchor length quality scoring
- `N079` Link score internal vs external target weighting
- `N080` Link score depth/article/section weighting
- `N081` Link score date-in-path freshness boost
- `N082` Link score nofollow/sponsored/ugc penalty
- `N083` Link score nav-chrome penalty
- `N084` Link score query-string duplicate-risk penalty
- `N085` Link score stable after tracking-param normalization

## S — Feeds & sitemaps (25)

- `N086` Feed candidate merge (advertised + well-known paths)
- `N087` Feed candidate cap (16 per site)
- `N088` RSS 2.0 item link parsing
- `N089` Atom entry alternate link parsing
- `N090` Atom enclosure/media link exclusion
- `N091` Feed XML entity decoding
- `N092` Feed relative URL resolution
- `N093` Sitemap entry loc parsing
- `N094` Sitemap lastmod parsing
- `N095` Sitemap priority parsing
- `N096` Sitemap changefreq parsing
- `N097` Sitemap index child discovery
- `N098` Sitemap entry ranking by priority/article/lastmod
- `N099` Recursive sitemap index BFS fetch
- `N100` Robots-declared + well-known sitemap merge
- `N101` Sitemap child same-host filtering
- `N102` Sitemap file budget limiting
- `N103` Sitemap URL utility/asset/trap filtering
- `N104` Sitemap duplicate loc removal
- `N105` Sitemap HTTP error tolerance (continue on failure)
- `N106` Feed HTTP error tolerance (continue on failure)
- `N107` Feed same-host article filtering
- `N108` Feed URL canonicalization
- `N109` Crawl-site sitemap seeding with 400 URL budget
- `N110` Deep indexer sitemap seeding with 800 URL budget

## D — Near-duplicate detection (10)

- `N111` 64-bit FNV-1a content fingerprint
- `N112` Whitespace-normalized content hash
- `N113` 4-word shingle extraction for short pages
- `N114` 64-bit SimHash over shingle stream
- `N115` Hamming-distance fingerprint comparison
- `N116` Shingle Jaccard similarity calculation
- `N117` Combined near-duplicate detector (SimHash OR Jaccard)
- `N118` Near-duplicate content skip in crawl_site
- `N119` Near-duplicate content skip in deep indexer
- `N120` Near-duplicate skip counter in deep-crawl log

## T — Storage & frontier (16)

- `N121` SQLite http_cache table
- `N122` SQLite crawl_seen ledger table
- `N123` HTTP cache entry read API
- `N124` HTTP cache entry write API
- `N125` Change counter persisted per URL
- `N126` Adaptive recrawl backoff schedule (up to 7 days)
- `N127` Due-recrawl query ordered by change count
- `N128` Seen-URL mark API with first/last seen timestamps
- `N129` Seen-URL repeat detection API
- `N130` Seen-URL count query
- `N131` Frontier queue listing by status
- `N132` Frontier failed-row retry with priority decay
- `N133` Frontier status-based clearing API
- `N134` WAL recovery resets interrupted rows to pending
- `N135` Busy timeout + NORMAL synchronous pragmas kept
- `N136` Queue source filter claim retained

## C — Crawler & deep site indexer (24)

- `N137` order_links_meta scored link ordering
- `N138` Backward-compatible order_links URL wrapper
- `N139` Per-bucket score sorting for frontier order
- `N140` Max links per page frontier breadth cap
- `N141` Respect-nofollow optional crawl switch
- `N142` Feed seeding during normal crawl_site
- `N143` Canonical visited-key dedup in crawl_site
- `N144` Final-URL duplicate skip in crawl_site
- `N145` Per-origin robots crawl-delay in crawl_site
- `N146` Priority-heap deep site crawler
- `N147` Deep crawler meta+feeds+sitemap unified frontier
- `N148` Deep crawler per-section page budget
- `N149` Deep crawler near-duplicate suppression
- `N150` Deep crawler seen-URL expansion mode
- `N151` Deep crawler canonical final URL dedup
- `N152` Deep crawler deterministic score+URL tie-break
- `N153` Internal-link miner article-like bonus
- `N154` Internal-link miner section-hub bonus
- `N155` Internal-link miner pagination penalty
- `N156` Internal-link miner utility/trap/asset filtering
- `N157` Candidate-host utility/trap/asset filtering
- `N158` Candidate-host query-string exclusion retained
- `N159` Sitemap fetch wrapper with configurable max files
- `N160` Robots rules passed to sitemap discovery

## P — APIs & CLI (34)

- `N161` POST /api/v1/index-site deep-index endpoint
- `N162` GET /api/v1/site site pages listing endpoint
- `N163` GET /api/v1/site section coverage aggregation
- `N164` GET /api/v1/site language distribution aggregation
- `N165` GET /api/v1/site latest publication timestamp
- `N166` GET /api/v1/frontier queue inspection endpoint
- `N167` POST /api/v1/frontier/retry failed requeue endpoint
- `N168` GET /api/v1/link-score policy debug endpoint
- `N169` GET /api/v1/robots parser inspection endpoint
- `N170` GET /api/v1/features feature catalog endpoint
- `N171` GET /sitemap.xml self-hosted indexed URL sitemap
- `N172` GET /robots.txt self-hosted crawler policy
- `N173` CLI begard index-site deep indexing command
- `N174` CLI index-site --max-pages flag
- `N175` CLI index-site --depth flag
- `N176` CLI index-site --delay-ms flag
- `N177` CLI index-site --max-sitemaps flag
- `N178` CLI index-site --max-per-section flag
- `N179` CLI index-site --no-sitemap flag
- `N180` CLI index-site --no-feeds flag
- `N181` CLI index-site --respect-nofollow flag
- `N182` CLI index-site --max-links flag
- `N183` CLI index-site upsert existing URLs preserving ids
- `N184` CLI begard frontier queue inspection command
- `N185` CLI frontier --status filter
- `N186` CLI frontier --limit flag
- `N187` CLI frontier --retry-failed flag
- `N188` CLI crawl-site --max-sitemaps/--no-feeds flags
- `N189` CLI crawl-site --max-links/--max-per-section flags
- `N190` CLI crawl-site --respect-nofollow flag
- `N191` Index-site API upsert by canonical URL
- `N192` Index-site API page list in JSON response
- `N193` Index-site API input validation for HTTP(S) URLs
- `N194` Index-site API bounded page/depth/delay limits

## Q — Query operators (25)

- `N195` site: matches subdomains as well as exact host
- `N196` -site: domain exclusion operator
- `N197` domain: alias for site:
- `N198` host: alias for site:
- `N199` title: alias for intitle:
- `N200` inurl: URL substring filter (multiple allowed)
- `N201` filetype: URL extension filter
- `N202` ext: alias for filetype:
- `N203` lang: language filter
- `N204` before: publication date upper bound
- `N205` until: alias for before:
- `N206` after: publication date lower bound
- `N207` since: alias for after:
- `N208` Persian/Arabic digit normalization inside date operators
- `N209` URL extension helper for filetype operator
- `N210` Subdomain-aware host matching helper
- `N211` Document query-filter helper shared by filters
- `N212` inurl/filetype/lang/date operator tokens excluded from scoring
- `N213` -site: exclusion respects subdomains
- `N214` Before/after date filters exclude undated docs deterministically
- `N215` Bare site: query lists domain docs with new filters
- `N216` Filters compose with phrase/intitle/exclusion operators
- `N217` Multi-term query filters applied in scoring/passage/semantic passes
- `N218` Host filter applied in ranked-OR fallback paths
- `N219` Case-insensitive language prefix matching

## E — Existing baseline capabilities (47)

- `E001` BM25F field-weighted search
- `E002` Persian ZWNJ dual-token indexing
- `E003` NFKC/Arabic Presentation Forms normalization
- `E004` Persian/Arabic digit folding
- `E005` Light Persian/English stemming
- `E006` Exact phrase operator
- `E007` -term exclusion
- `E008` intitle: operator
- `E009` site: operator
- `E010` Semantic char n-gram cosine layer
- `E011` Curated synonym/expansion score boost
- `E012` Learned word-network soft expansions
- `E013` Title-coverage bonus
- `E014` Exact-title phrase premium
- `E015` Term-proximity passage bonus
- `E016` Document quality prior
- `E017` News freshness intent boost
- `E018` Host-label navigational matching
- `E019` Domain in-link authority tie-breaker
- `E020` Domain diversity result cap
- `E021` Google-style sitelinks eligibility
- `E022` Single sitelink result per page
- `E023` Did-you-mean spell correction
- `E024` Title-phrase prefix suggestions
- `E025` OpenSearch suggestion endpoint
- `E026` Related searches chips
- `E027` Real favicon proxy with cached icons
- `E028` Dual SQLite store (docs/vocab/queue/search log)
- `E029` Atomic docs.json persistence + hot reload
- `E030` 24/7 background light crawler
- `E031` Frontier hysteresis lanes
- `E032` Rotational known-page recrawl
- `E033` Robots.txt respect on every fetch
- `E034` Sitemap discovery (baseline)
- `E035` Bulk concurrent seed crawling
- `E036` New-site discovery from outlinks
- `E037` URL canonicalization (baseline)
- `E038` WAL SQLite mode with busy timeout
- `E039` v3 windowed learned word associations
- `E040` Registrable-domain association dedup
- `E041` Multilingual noise-token filtering
- `E042` Search API with snippets/highlights
- `E043` SSR RTL search frontend
- `E044` Dark mode
- `E045` Keyboard-accessible suggestions
- `E046` TUI crawler manager
- `E047` 50-level search benchmark ladder

## L — Lexicon, translation, topics & sorter agent (35)

- `N220` External JSON lexicon replaces hard-coded synonym/concept match table
- `N221` Seed lexicon shipped as seeds/lexicon.json
- `N222` Runtime growable lexicon persisted atomically to data/lexicon.json
- `N223` ZWNJ-insensitive canonical lexicon keys
- `N224` Automatic reverse translation links (fa<->en)
- `N225` Lexicon merges seed + runtime overlay on every index build
- `N226` Lexicon entries carry translations, synonyms, related terms, meaning, topic, provenance
- `N227` Lexicon multi-word expansion tokenized at query scoring time
- `N228` Lexicon related terms soft-expand queries without satisfying coverage
- `N229` Lexicon-aware related search enrichment
- `N230` Keyless Google Translate gtx provider
- `N231` MyMemory translation fallback provider with response validation
- `N232` Automatic unknown-term selection from corpus titles/meta/headings/vocabulary
- `N233` Background auto-lexicon growth loop with persistent JSON save
- `N234` Live lexicon hot-swap into running index without rebuilding postings
- `N235` Sorter AI agent config loaded from .env at the repo root and process env
- `N236` Sorter agent defaults: openai / http://localhost:20128/v1 / oc/deepseek-v4.1-flash-free
- `N237` Sorter agent OpenAI-compatible chat-completions client with optional bearer key
- `N238` Sorter agent structured word enrichment (translations/synonyms/related/meaning/topic)
- `N239` Sorter agent JSON extraction tolerant of code fences/prose
- `N240` Sorter agent hallucinated-key filtering against requested words
- `N241` Sorter agent graceful degradation to keyless translation when unavailable
- `N242` Background sorter agent loop with telemetry (/api/v1/sorter)
- `N243` CLI --sorter-agent / --no-sorter-agent and --no-auto-lexicon server flags
- `N244` Manual sorter cycle trigger POST /api/v1/sorter/run
- `N245` Lexicon inspection API GET /api/v1/lexicon?term=
- `N246` Lexicon growth API POST /api/v1/lexicon/grow?word=
- `N247` Automatic site-topic classifier from growing lexicon + title keyword IDF
- `N248` Site topic profiles persisted to <data>/topics.json with atomic rename
- `N249` Sorter-agent enrichment of site profiles (labels, keywords, Persian summary)
- `N250` Topic rebuild preserves agent-written summaries
- `N251` Topics inspection API GET /api/v1/topics?domain=
- `N252` CLI lexicon/topics/sorter commands
- `N253` .env.example template with sorter and lexicon settings
- `N254` Feature pack modularized into config/lexicon/translate/topics/sorter modules

## M — Query intelligence, facets, sort & UI pack (50)

- `N255` Query intent classification into 7 classes
- `N256` Persian intent label in search response and UI badge
- `N257` Query language auto-detection (fa/en/ar/und)
- `N258` Query topic inference from bilingual lexicon
- `N259` Topic-aware ranking prior (gentle per-topic boost)
- `N260` Transactional/how-to intent content marker boost
- `N261` topic: and cat: query operator
- `N262` Topic-filtered search over auto document topics
- `N263` Near-duplicate title suppression within a domain
- `N264` Near-duplicate body verification before suppression
- `N265` Persian-to-Latin transliteration engine
- `N266` Query acronym detection and lexicon expansion
- `N267` Query refinement suggestions from lexicon relations
- `N268` Topic facet counts across result window
- `N269` Language facet counts across result window
- `N270` Domain facet counts across result window
- `N271` Publication-year facet counts across result window
- `N272` Newest-first sort option in search API
- `N273` Query suggestions returned in search response
- `N274` Question detection (؟/? and interrogative terms)
- `N275` Operator-presence detection in query metadata
- `N276` GET /api/v1/query-intel endpoint
- `N277` GET /api/v1/transliterate endpoint
- `N278` Structured SearchOut intent/topic/lang metadata
- `N279` Result topic label in API hits
- `N280` Intent badge on results page
- `N281` Query topic badge on results page
- `N282` Query language badge on results page
- `N283` Question and operator metadata badges
- `N284` Per-result topic badge from lexicon
- `N285` Relevance/newest sort toggle links
- `N286` Clickable topic facet chips with counts
- `N287` Clickable language facet chips with counts
- `N288` Clickable domain facet chips with counts
- `N289` Clickable year facet chips with counts
- `N290` Active facet chip toggles/removes its operator
- `N291` Advanced search tools panel (domain/lang/topic/year)
- `N292` Datalist autocomplete for site/topic filters
- `N293` Clear-query button inside search box
- `N294` Voice search via Web Speech API
- `N295` Copy search link button with clipboard fallback
- `N296` Web Share API share button with clipboard fallback
- `N297` Print-friendly results button
- `N298` Help dialog listing operators and shortcuts
- `N299` Question-mark keyboard shortcut for help dialog
- `N300` Recent-search chips restored on results page
- `N301` Homepage topic chips with site counts
- `N302` Homepage site cards showing auto topic/summary
- `N303` Previous/next pagination controls
- `N304` Sticky results topbar, skip link, reduced-motion and print CSS

## N — AI Mode, streaming answers & accounts (50)

- `N305` Streaming AI Overview card on search result pages (SSE)
- `N306` Dedicated AI Mode chat page at /ai with full-height layout
- `N307` AI Mode submit pill inside the search box
- `N308` AI Mode tab in results navigation
- `N309` Results tabs: All, AI Mode, News and Sites
- `N310` Sites vertical grouping results into domain cards
- `N311` AI Overview staged loading indicator (searching/reading/writing/composing)
- `N312` Animated shimmer skeleton placeholders for AI answers
- `N313` Right-side AI source cards with favicon, domain and topic
- `N314` Inline [n] citation markers in AI answers
- `N315` Collapsible AI Overview with show-more/show-less toggle
- `N316` Copy AI answer button with clipboard feedback
- `N317` Continue in AI Mode link prefilled with the query
- `N318` Grounded extractive fallback answers in Persian and English
- `N319` OpenAI-compatible SSE streaming client over reqwest bytes_stream
- `N320` Non-SSE JSON chat-completion response fallback
- `N321` Multi-turn chat history window passed to AI agent
- `N322` Thread creation and continuation via /api/v1/ai/stream thread parameter
- `N323` AI Mode sidebar with recent conversation threads
- `N324` Sidebar thread search/filter input
- `N325` Thread rename API with ownership check
- `N326` Thread delete button and API
- `N327` Localized follow-up suggestion chips under AI answers
- `N328` Per-message thumbs up/down feedback persisted in SQLite
- `N329` AI agent telemetry endpoint /api/v1/ai/status
- `N330` Non-streaming JSON AI overview endpoint /api/v1/ai/overview
- `N331` SQLite-backed AI overview answer cache with source snapshot
- `N332` Notebooks list, create and delete APIs and dialogs
- `N333` Notebook notes add and delete
- `N334` Guest identity cookie for anonymous chat persistence
- `N335` HttpOnly SameSite session cookie for authenticated users
- `N336` User signup with username/password/email validation
- `N337` Iterated salted password hashing and login verification
- `N338` Logout endpoint clearing the session cookie
- `N339` Profile update for display name and email
- `N340` Account dashboard page with thread/message/notebook/search stats
- `N341` Per-user and per-guest recent search logging
- `N342` Colored initial avatar generated from username
- `N343` Header account widget with login/signup or avatar
- `N344` Server-rendered login and signup pages
- `N345` Server-rendered account profile and activity page
- `N346` Auto-resizing AI Mode composer textarea
- `N347` Typing cursor animation during AI streaming
- `N348` Client-side Markdown renderer: headings, lists, tables, code, quotes
- `N349` Threads and notebooks scoped by stable user or guest identity key
- `N350` Assistant message source snapshots persisted per message
- `N351` Favicon source chips in AI Mode message bubbles
- `N352` AI_AGENT_* env configuration with SORTER_AGENT_* credential fallback
- `N353` CLI --ai-agent and --no-ai-agent service overrides
- `N354` About page with live index stats and API overview

## O — React + TypeScript UI pass, settings & search polish

- `O401` React + TypeScript + Vite single-page frontend under web
- `O402` Vite production bundle served by Rust at /app.js and /app.css
- `O403` SPA page routes for home, search, AI Mode, login, signup, account and about
- `O404` Minimal Google-like home page with search box and quiet links only
- `O405` Removed homepage trending chips, topic grids and promotional clutter
- `O406` Lightweight client router with History API navigation
- `O407` Persistent display settings drawer (theme, language, font, density, accent)
- `O408` Animation toggle and reset-preferences control in settings
- `O409` System/light/dark theme preference with live OS change tracking
- `O410` Automatic RTL/LTR direction switching from query or page language
- `O411` Manual language override: auto, Persian RTL, English LTR
- `O412` Font-size scaling (small, medium, large) via CSS variables
- `O413` Comfortable/compact density preference
- `O414` Four accent palettes (amber, blue, rose, emerald)
- `O415` Advanced search filters moved into the settings drawer
- `O416` Advanced filters combine site, language, topic and date operators
- `O417` SVG icon system replacing emoji throughout the UI
- `O418` Account menu replacing scattered top-bar links
- `O419` Focused results page with tabs, did-you-mean, pagination and compact actions
- `O420` AI Overview card with loading stages, source cards and follow-up chips
- `O421` Streaming AI Mode chat with sidebar, threads and notebooks
- `O422` Safe client-side Markdown renderer for streamed AI answers
- `O423` Natural, direct AI prompt and fallback tone (answer first, no boilerplate)
- `O424` Fallback answers extract snippet sentences instead of site titles
- `O425` Source-diverse sentence selection with query-overlap ranking and dedup
- `O426` Same-script synonym expansions no longer satisfy subject coverage
- `O427` Cross-script translations still count as concept coverage
- `O428` Joined Persian compound splitting into two vocabulary terms
- `O429` Adjacent-term phrase bonus for contiguous query bigrams
- `O430` Settings drawer, responsive mobile layout and print/reduced-motion CSS


## P — Glass redesign, homepage magazine feed, AI grounding & relevance pass

- `P431` Glassmorphism cards across search, AI and account surfaces
- `P432` Large centered glass logo and gradient wordmark on the homepage
- `P433` Single search affordance: visible search icon and labelled submit pill
- `P434` Homepage AI Mode start button moved to the top corner
- `P435` GET /api/v1/home with live stats, recent magazine posts, top domains and languages
- `P436` Homepage magazine feed of recent article pages from indexed sites
- `P437` Magazine feed excludes archives, contact/about, ads and recruitment pages
- `P438` Three homepage stat cards with real SVG charts
- `P439` Top-domain bar chart, language share bars and crawler queue stacked bar
- `P440` Homepage stat cards link to live stats and about page
- `P441` Guest AI Mode notice: sign in to save chats
- `P442` Notebook panel and notebook UI removed from AI Mode and account pages
- `P443` Results and AI Overview aligned to the page start (right RTL / left LTR)
- `P444` Thin separators between individual search results
- `P445` AI sources prefer specific article pages over site homepages
- `P446` AI excerpts are complete query-relevant page sentences, not SERP teasers
- `P447` AI fallback picks the strongest sentence across all sources as the lead
- `P448` AI cleanup strips prices, view counts, author stamps and navigation boilerplate
- `P449` Persian learning/teaching/price terms are required subject concepts in ranking
- `P450` Homepages are down-ranked for informational queries in favour of specific articles
- `P451` Low-value search filtering for dictionary junk, error pages and loading shells
- `P452` Long how-to stopword handling for colloquial Persian questions

## V — Side-by-side AI layout, grounded AI answers, fast fetch & role-split crawler pool

- `V453` Two-column results layout with AI Overview attached on the opposite side (RTL: results right, AI left; LTR mirrored)
- `V454` Results layout collapses cleanly to a single column at ≤900px
- `V455` AI Mode thread and composer centered via auto inline margins
- `V456` `/about` renders live stats using domain count (fixes array-object React crash)
- `V457` Mobile-only AI Mode sidebar buttons hidden on desktop and shown in mobile drawer media query
- `V458` Results URL/breadcrumb percent-decoding for readable Persian paths
- `V459` AI Overview prompt answers the user's question directly from sources (no results narration, no preamble)
- `V460` AI Mode prompt frames search as a tool, keeps conversation memory, and answers first
- `V461` Fast web-fetch tool fetches top sources with timeout and byte caps
- `V462` HTML-to-text fetch extractor strips scripts, styles, nav, header, footer, aside and comments
- `V463` Fetch sentence extractor prefers definitional, verb-bearing, subject-leading sentences and skips nav chrome
- `V464` AI retrieval prefers article pages and skips topic/label/tag/category/author listing pages
- `V465` Lexicon sanitizer rejects malformed machine translations, markup fragments, URLs and long phrases
- `V466` Fallback extractor requires subject-term overlap and filters marketing/list-heavy/off-topic sentences
- `V467` Index-time Persian compound decompounding connects joined and spaced spellings (`جاوااسکریپت` ↔ `جاوا اسکریپت`)
- `V468` Script-aware prior demotes non-title English pages for Persian queries
- `V469` Configurable crawler worker pool defaults to 20 workers
- `V470` Role split: 5 new-site workers, 10 main-section workers, 5 misc/news pagination workers
- `V471` Worker role classifier recognizes `/main`, `/news`, `/blog` hubs and `/news/pageN` pagination
- `V472` Auto-crawl seeds new sites, main sections and pagination candidates under role quotas
- `V473` `/api/v1/crawler` exposes worker count, role plan and last per-role batch counts
- `V474` CLI flags `--crawler-workers`, `--new-site-workers`, `--main-section-workers`, `--misc-page-workers`
- `V475` Crawler default auto-crawl batch follows the worker pool size (up to 64)
- `V476` Rust tests for joined-compound ranking, AI prompt/fallback filtering and worker role planning
- `V477` Duplicate document ids healed on load/save and index build so postings/snippets resolve to the right page
- `V478` Query-time Persian compound splitting keeps lexicon translations and requires phrase adjacency

## W — SOUL-guided tool-only AI agent, attached AI layout & search-algorithm upgrades

- `W479` `SOUL.md` agent charter compiled into the AI system prompt
- `W480` AI may only search the index via the `search_begard` tool call
- `W481` Arbitrary live page fetching removed from AI retrieval
- `W482` First AI turn forces `search_begard` with named `tool_choice`
- `W483` Multi-round tool loop appends tool results and preserves consulted sources
- `W484` No-result fallback says so honestly and labels general guidance as outside results
- `W485` Results + AI Overview confined to a centered max-width grid
- `W486` AI Overview sits on the opposite side of results (RTL left / LTR right)
- `W487` Results column capped at 740px, AI column at 340–410px
- `W488` Soft-AND coverage relaxation when strict AND yields fewer than 3 candidates
- `W489` `آموزش/آموزشی` optional intent words while `یادگیری` remains required
- `W490` RM3 pseudo-relevance feedback expansion over top-10 candidates
- `W491` Sequential Dependence Model ordered-bigram saturation bonus
- `W492` Separate title contiguous-phrase bonus
- `W493` Single-term title identity boost
- `W494` Fallback excerpt keeps parentheses/meaningful years while dropping prices/counts
- `W495` Definitional fallback demotes event/ceremony sentences
- `W496` Wikipedia navbox/category tokens filtered from AI excerpts
- `W497` Low-value document flags precomputed at index build (per-posting body lowercasing removed; ~90x faster multi-term scoring)
- `W498` Near-duplicate dedupe caches per-document word sets and only inspects the top result window
- `W499` `SOUL.md` rewritten in English as an explicit autonomous agent charter: review-first, only `search_begard`, answer-over-summary, 10-line good / 15-line failed-search rules
- `W500` `search_begard` tool schema gains a required `top_k` result-count parameter, clamped to the configured maximum at runtime
- `W501` Tool prompts instruct the agent to review `SOUL.md` first, call `search_begard(query, top_k)`, then judge result relevance
- `W502` Prompt rules require an own-words answer of at least 10 lines for good results and at least 15 lines of honest explanation for a wrong/empty search
- `W503` Extractive fallback relevance gate emits answer-first output for good results and a 15-line failed-search explanation listing checked sources for weak/empty results

## X — Per-agent flags, finder-helper agent & AI gating

- `X505` Per-agent CLI switches: all agents off by default, explicit `--no-*` wins and overrides `.env`
- `X506` `--sorter-agent` / `--no-sorter-agent` controls the sorter agent; disabling also stops the auto-lexicon loop
- `X507` `--search-agent` / `--no-search-agent` controls user-facing AI Overview and AI Mode (`--ai-agent` kept as alias)
- `X508` `--finder-helper-agent` / `--no-finder-helper-agent` controls the legacy finder-helper agent
- `X509` Disabled search agent rejects `/api/v1/ai/overview` and `/api/v1/ai/stream` with HTTP 503 instead of generating
- `X510` `ai_answer_json` returns a disabled marker when the search agent is off
- `X511` `/api/v1/ai/status` exposes `available` / `config.enabled`; `/api/v1/search-agent` aliases it
- `X512` React `AiStatusProvider` hides the AI search pill, AI Mode tab/menu/CTA and AI Overview when off
- `X513` `/ai` renders a disabled notice with the `--search-agent` hint instead of starting SSE or chat threads
- `X514` `FinderHelperConfig` (`FINDER_HELPER_AGENT_*`) with endpoint/model fallback to `SORTER_AGENT_*` and secret-free `public_info`
- `X515` Finder-helper model discovery parses OpenAI-compatible `data`/`models`/array responses with dedup and bad-entry skipping
- `X516` Strict-JSON indexing probe benchmarks models on valid terms/topics/queries proposals plus latency
- `X517` SQLite `finder_models`, `finder_benchmarks` (bounded history) and `finder_suggestions` tables persist helper output
- `X518` Finder-helper cycle stores models, benchmark rows and sorter/index-management suggestions, preferring the best model
- `X519` Graceful finder-helper fallback keeps the configured/preferred sorter model when discovery or benchmarks fail
- `X520` `GET /api/v1/finder-helper` reports status/config/models/benchmarks/suggestions; `POST /api/v1/finder-helper/run` triggers a cycle
- `X521` Finder-helper background loop starts only when enabled; CLI `finder-helper [--run]` exposes the same state
- `X522` Rust tests cover default-off AI/sorter/finder config, model parsing, probe scoring, disabled cycle/fallback and AI gating

## Y — Rebuilt search sections (همه / هوش مصنوعی / اخبار / سایت‌ها)

- `Y523` Rebuilt search sections nav: segmented glass pill tabs with icons, clear active state and copy-link action
- `Y524` Backend `section=news` search parameter filters candidates to real news articles
- `Y525` `is_news_doc` classifier requires news-outlet or article-path/date/title signals and rejects homepages, wiki, topic/tag/category/archive/listing pages
- `Y526` News section orders dated articles newest-first, then relevance
- `Y527` News section renders Persian formatted dates on results and explains the filter in its empty state
- `Y528` AI is an inline section on the results page (full answer, sources, Continue in AI Mode) instead of leaving the page
- `Y529` Sites section has a header with domain count and an empty state; all/news sections keep pagination and suggestions only where relevant
- `Y530` Full multi-token/question queries no longer emit vocabulary-mutation suggestions (پیشنهاد garbage like چیست/چیستی/چیستند)
- `Y531` AI sidebar appears only in the All section; News and Sites stay focused without AI clutter
- `Y532` Rust tests cover news classifier articles/listings/homepages/wiki and question-suggestion guard

## Z — Search-agent pipeline rebuild (query planning → passages → refinement → grounded answer)

- `Z533` New `ai_pipeline` search-agent retrieval module: query understanding, intent classification, focused sub-query planning
- `Z534` Pipeline contextualizes short/follow-up questions against the latest user turn before planning
- `Z535` Comparison queries split into both entities; compound `و`/`and` questions split into clauses; how-to adds a tutorial sub-query
- `Z536` Multi-query candidate fusion with per-rank retrieval weights and score de-duplication by document position
- `Z537` Passage reranker scores term coverage, title/body/host fit, intent fit (definition/howto/news/list), quality priors and topic prior
- `Z538` Homepage, listing/topic/tag/category/search/cart pages and low-value shell docs are rejected as AI passages; weak incidental mentions below a relative floor are dropped once a strong match exists
- `Z539` Adaptive refinement round runs intent/definition/translation sub-queries when first-round evidence is weak or thin
- `Z540` Sufficiency gate + confidence score decide whether answers have enough grounded evidence
- `Z541` Source selection keeps ≤2 passages per domain and emits selected passages as numbered `AiSource` excerpts
- `Z542` Pipeline stage progress is streamed as SSE `status` events during AI Overview and AI Mode retrieval
- `Z543` `/api/v1/ai/overview` response includes `search` metadata: intent, topic, confidence, sufficiency, query/round counts
- `Z544` Tool loop pre-attaches ranked planner evidence numbered [1]..[n] and allows `search_begard` refinement calls when needed
- `Z545` Consulted-source numbering is stable across planner evidence and tool results (duplicate URLs reuse their index)
- `Z546` Tool loop now permits up to 4 rounds and forces search only when no planner evidence was attached
- `Z547` Rewritten SOUL.md agent charter documents the understand/plan/search/rerank/refine/write pipeline and evidence rules
- `Z548` Rust tests cover pipeline intents, comparison splitting, listing rejection, domain diversity, follow-ups, refinement stages and AI agent fallback
- `Z549` `download` intent added; intent words (آموزش/دانلود/بهترین/توضیح…) are excluded from subject terms so a Python page still covers «آموزش پایتون»
- `Z550` AI agent defaults to the top 3 sources (AI_AGENT_MAX_SOURCES=3); the model is instructed to read each source's AI-summarized snippet and use only useful answer content
- `Z551` Definition/list/how-to answers require the subject in the source title or domain; incidental body mentions are penalized and rejected by the pipeline sufficiency gate and the extractive fallback gate
- `Z552` Auto-crawl defaults to a 60s cycle and 4 pages per tick; the docs.json hot-reload watcher shares the crawl lock to prevent duplicate rebuilds/memory blow-up
- `Z553` AI Overview cache key bumped (`ov:3:` → `ov:4:` → `ov:10:`) so stale pre-pipeline answers are invalidated
- `Z554` Tests now 134: incidental definition mentions rejected, intent words excluded from subject coverage, how-to off-subject articles dropped
- `Z555` Extractive lead selection prefers subject-first definitional sentences and demotes continuation mentions (همچنین/also), so «آموزش پایتون» leads with the Python definition
- `Z556` One-word navigational queries match translated domain labels (بازار → cafebazaar), allow the site homepage/listing as the intended destination, rank host matches first, and extract the answer only from the top source
- `Z557` Navigational pipeline/fallback tests cover بازار → cafebazaar.ir homepage over Wikipedia Chrome Web Store mention
- `Z558` Brand + download queries (دانلود بازار) treat the matching domain homepage (cafebazaar.ir) as the destination; extractive answer takes the top source's first sentence for one-word navigational queries
- `Z559` Host-first ranking prefers the root-domain homepage over subdomains and deep pages (cafebazaar.ir over mag.cafebazaar.ir); navigational fallback ignores definition cues so the homepage's first sentence leads
- `Z560` Query planner always adds a bare-subject sub-query with intent words stripped («دانلود بازار» → «بازار»), so brand homepages enter the candidate pool for download/how-to queries
- `Z561` AI charter/prompts: own knowledge comes first; search_begard is an optional tool for fresh/current/local facts; use only relevant/consistent results with [n], ignore irrelevant/junk/contradictory results, and always give a complete helpful answer


## AA — MWMBl-inspired ranking + coverage-driven crawl (newest)

- `AA562` MWMBl-inspired match-feature ranker (`src/rank_features.rs`): per-field last-match position, matched length, match score, matched-term count and proportion for title/extract/domain/tokenized-domain/path
- `AA563` Ranker applies Mwmbl's exponential partial-match penalty (2^(matched−possible)) and rewards matches that end early in the field, so a full early title match beats scattered late body tokens
- `AA564` Ranker combines fields with Mwmbl weights (title 4×, extract 1×, domain 2×, tokenized domain 2×, path 1×), an exponential URL-length penalty and a domain-authority factor
- `AA565` Majority-terms gate prevents a document matching only half (or fewer) of a multi-term query from earning match-feature score; the bonus is applied to the top 250 candidate window for speed
- `AA566` Prefix matching for incomplete terms (word-prefix mode) plus exact word-boundary matching for complete queries, with tests for boundaries, early match, gates, domains and paths
- `AA567` Demand-driven gap seeding: `Store::gap_queries` reads recent search_log queries with 0–1 hits and the auto-crawler boosts frontier URLs whose domain/path matches those gap terms (Mwmbl seed-crawl idea: crawl where the index lacks content)
- `AA568` Gap terms use the shared index tokenizer, drop stopwords/one-char/numeric tokens, and add Persian→Latin transliteration aliases so «ماینکرفت» can match Latin URL/domain labels; URL paths are percent-decoded before matching
- `AA569` Frontier seed batches are round-robin interleaved across domains with a per-domain cap (`round_robin_by_domain`), so one large site cannot monopolize a seed round (Mwmbl seed-crawl rounds)
- `AA570` Question/function words are dropped from scoring whenever the query still has a content term, regardless of query length, so «ماینکرفت چیست» searches the subject instead of requiring «چیست» on the page (fixes unrelated SERPs for short questions)
- `AA571` Single-term queries prefer pages whose title/headings (or host label) contain the term over pages that only mention it in the body, when at least two titled matches exist; site: queries are exempt

## AB — Optional AI `web_fetch`, MWMBl MMR diversity & seed-domain productivity (newest)

- `AB572` Optional AI `web_fetch` OpenAI function tool (`src/ai_agent.rs`) alongside `search_begard`, enabled when `AI_AGENT_WEB_FETCH=true` (default for the search agent)
- `AB573` `web_fetch` SSRF guard (`fetch::is_blocked_host`) rejects localhost/.local/.internal/loopback/private/link-local/IPv6-ULA hosts; only public http(s), capped redirects, content-type, byte budget and title extraction
- `AB574` Tool loop executes `web_fetch`, emits a `fetching` SSE status, numbers/reuses sources stably as `[n]`, and returns a graceful failure message without inventing page content
- `AB575` SOUL.md and agent prompts allow optional `web_fetch` sparingly for precise factual/latest-news details missing from snippets, cite used pages, ignore irrelevant/contradictory text and keep own knowledge first
- `AB576` Live AI retrieval enrichment: for `news`/`factual` intents with `web_fetch` enabled, the top 1–2 source pages are fetched concurrently within `AI_AGENT_FETCH_TIMEOUT_MS` and the snippet is replaced with query-relevant page text (indexed snippet stays on failure)
- `AB577` CLI switches `--web-fetch`/`--no-web-fetch` override `AI_AGENT_WEB_FETCH`; `/api/v1/ai/status` exposes `config.web_fetch`; startup log reports web-fetch state; injectable FetchFn test covers blocked hosts and disabled config
- `AB578` MWMBl-style MMR diversity re-ranking (`src/mmr.rs`): bounded top window (50), lambda 0.7, similarity = 0.8 same-domain + 0.2 title/extract bag-of-words cosine, rank-based relevance; tests for duplicate demotion and tail preservation
- `AB579` MMR runs after near-duplicate-title suppression and before the per-domain cap, softly demoting same-domain/near-duplicate hits without dropping them (site: queries remain exempt)
- `AB580` MWMBl seed-domain productivity scoring: new `crawl_domain_stats` table in SQLite with EWMA new-pages/fetch (0.8/0.2 ≈ last 5 crawls), fetch/new-page counters and timestamps
- `AB581` Consecutive-stale streak per domain resets on a new page; `Store::stale_domains(6)` returns recently (24h) dry domains
- `AB582` Auto-crawler skips stale domains for new-site/deep-page seeding unless a demand-gap query explicitly boosts them (`crawler::skip_stale_seed`), and adds productivity boosts (`crawler::productivity_boost`) to candidate hosts and page priorities
- `AB583` Tests for domain productivity/stale tracking, stale-seed override, productivity boost clamping, live web-fetch intent gate; release rebuilt and live agent restarted with optional web fetch


## AC — Single-term brand accuracy fix (newest)

- `AC584` Single-term queries with any title/host-label match restrict results to those pages (previously needed >=2 title matches, so brand queries like «مایکت» returned unrelated sites mentioning the brand in footer/body text)
- `AC585` When no title/host match exists, single-term queries prefer pages naming the term in meta description/headings over body-only mentions; body-only fallback still applies when no primary match exists
- `AC586` Test covers a titled brand homepage winning over three body-only mention pages; live search for «مایکت» now returns myket.ir only instead of shad.ir/tci.ir/namafar.ir/omidbank.ir


## AD — AI sorting option (top-50 JSON re-rank) (newest)

- `AD587` UI AI sorting toggle in the top bar next to settings/account plus a Settings > Search & AI switch with explanation; persisted in localStorage prefs (`aiSort`), hidden when search agent is off
- `AD588` `GET /api/v1/search?ai_sort=1` passes the top 50 results as JSON (`index/title/url/domain/snippet`) to the AI model after the normal search algorithm and applies the returned JSON permutation before facets, pagination and snippets are built
- `AD589` New pure module `src/ai_sort.rs`: strict JSON system/user prompt, robust order parser accepting `{order:[…]}`, wrapper keys, bare arrays, indices, objects or URLs, zero/one-based tolerance, dedupe and missing-result append
- `AD590` Standalone `POST /api/v1/ai-sort` accepts `{query, results:[…]}` JSON (max 50) and returns `{order, results, used_llm, took_ms, error}` reordered by relevance
- `AD591` Deterministic lexical fallback sorter (title/domain/snippet term scoring + original-rank tiebreak) reorders results when the LLM endpoint is disabled/rate-limited/times out, reports `ai_sort_error` and `ai_sort_used_llm=false`
- `AD592` LLM sort orders cached in SQLite `ai_cache` keyed by model + query + FNV hash of candidate URLs; index read lock is released during the network call and order is rejected if the index changed meanwhile; sitelink promotion is skipped so AI order is final
- `AD593` Config `AI_AGENT_SORT_ENABLED` (default true when search agent on), `AI_AGENT_SORT_TIMEOUT_SECS` (25s), CLI `--ai-sort`/`--no-ai-sort`, `/api/v1/ai/status` config fields, startup log reports ai-sort state; `.env.example` documented
- `AD594` Results page shows an AI sorting status banner (loading / sorted by AI with ms / local fallback / not applied + turn off) and tests cover message JSON, parser variants, heuristic ordering and `apply_order` (155 Rust tests pass)


## AE — Defaults, suggest-site footer, full-width glass UI (newest)

- `AE595` AI sorting is off by default on the client (`aiSort: false`) and on the server (`AI_AGENT_SORT_ENABLED=false` default, `.env.example` false); toggle lives only in Settings > Search & AI and is hidden unless both search agent and ai-sort flag are on
- `AE596` Footer `Suggest a site` link on home, results and AI pages opens `/suggest-site`: an LLM-free textarea + submit form page (login-gated; signed-out users see sign-in/create-account actions)
- `AE597` `POST /api/v1/suggest-site` requires a valid logged-in session (401 for guests), finds http(s) URLs / bare domains in the free-form message deterministically (bounded 5, SSRF/localhost/private hosts rejected), and enqueues them with `user-suggest` source + priority 950 for the next crawl round
- `AE598` `Store::queue_suggest` upserts the frontier row (reactivating crawled/failed, leaving in-progress untouched) so the crawl-management agent picks user suggestions first in the next auto-crawl tick
- `AE599` Home search hero is full-width with a larger search box; top bar and panels span the full viewport with wider padding
- `AE600` AI Overview card is horizontal (answer left, sources right) with a shorter scrollable answer and related-site chips + related-news cards directly underneath; collapses to a column on small screens
- `AE601` Glassmorphism pass: page ambient gradient, translucent blur surfaces on top bar, section tabs, result list, cards, AI card and related boxes; results list/tabs span edge-to-edge with cards touching the page edges; `/suggest-site` page follows the same glass style


## AF — Wider AI column, paragraph collapse + inline chat, real web_fetch, liquid glass (newest)

- `AF602` Results AI sidebar is wider (`minmax(420px,46%)`) so indexed results yield space to the AI answer; related sites/news boxes sit beneath the AI card
- `AF603` AI Overview defaults to the first paragraph; a «بیشتر» button expands the full answer (pushing the boxes below down) and becomes an «^» collapse button when expanded
- `AF604` Inline mini chat box under the AI answer: submitting a question navigates straight into AI Mode chat (`/ai?q=…`)
- `AF605` Real `web_fetch` upgraded for agentic use: accepts `url` or `urls` (up to 4 concurrent live HTTP fetches, 2400-char readable excerpts, SSRF guards), tools/prompts require fetching for latest/current/verifiable facts, agent loop allows 6 rounds
- `AF606` Explicit URLs pasted in a query are really fetched server-side (`query_urls`) and become the primary numbered AI sources even without model tool calls
- `AF607` Live enrichment now fetches up to 3 news / 2 factual source pages with a longer 7s timeout and 1200-char excerpts before writing
- `AF608` Soft bright ambient gradient background plus liquid-glass result cards (per-result frosted gradient panels, specular inset highlights, hover lift) and boxed glass surfaces across the UI

## AG — Home scale −10%, JSON top-50 site selection + real full-page text for AI (newest)

- `AG609` Home screen elements scaled down ~10% (hero mark, wordmark, tagline, search box, panels, post/stat cards, charts, footer)
- `AG610` AI overview/chat retrieval sends the top 50 indexed results to the model as a JSON candidate list (index, title, url, domain, snippet)
- `AG611` The model ranks/selects which candidate sites are relevant (`ai_sort::sort_with_llm`, serialized JSON prompt with deterministic heuristic fallback) so it works even without provider tool-calling
- `AG612` New full-page fetcher (`fetch_raw` + `fetch_page_full`, SSRF-guarded, up to 5000 chars of readable text) reads the selected real pages concurrently
- `AG613` Selected sites' full extracted text becomes the primary numbered AI sources (up to 4, distinct domains preferred, indexed snippets only as supplement) for both AI Overview and AI Mode chat
- `AG614` Explicit URLs pasted in a query are fetched full-text first (5000 chars) and merged as primary sources
- `AG615` SSE `selecting` progress stage reports how many top results were sent to AI for site selection before full-text fetching; overview cache key bumped to `ov:11`
- `AG616` Selection/fetch pipeline runs server-side before generation, so AI answers rely on real page text even if the model never emits tool calls

## AH — Liquid glass on results-page boxes + search history (newest)

- `AH617` Results-page liquid glass restored on all boxes: removed the transparent `.result` override so each indexed result is a frosted gradient glass card; AI card, related sites/news boxes, source cards, section tabs and top search bar get layered specular glass styling
- `AH618` Soft bright ambient gradient background now actually renders (removed the later duplicate `body` background override) with a stronger dark-theme gradient so glass surfaces visibly refract color
- `AH619` Search history stored per identity in SQLite `user_searches` (logged-in user or guest cookie) and exposed at `GET /api/v1/history` (20 recent, deduped) and `DELETE /api/v1/history` (all) / `?q=…` (one)
- `AH620` `GET /api/v1/search` on page 0 records the query in the caller's history; rapid duplicate logs within 120s are collapsed
- `AH621` SearchBox history dropdown: focusing an empty search box shows recent searches with a clock icon, each clickable to re-run, per-item remove (×) and clear-all (پاک کردن همه)
- `AH622` History is mirrored to localStorage (`begard_search_history_v1`) and merged with the server list so guests see history instantly and across reloads
- `AH623` Searches from results pages and AI Mode are recorded into history automatically
- `AH624` `Store::delete_user_search` supports removing one or all history rows, with a unit test covering both

## AI — Speed pass: cached home, instant AI stream start, cached overview answers (newest)

- `AI625` Homepage aggregate (`GET /api/v1/home`) is cached in memory for 20s (and invalidated on reload), cutting ~640ms docs scan to ~1ms for repeat loads
- `AI626` AI SSE responses return immediately with TTFB near-zero: retrieval, live page fetching and LLM generation now run in a background task that pushes status events live instead of buffering before the stream starts
- `AI627` AI Overview streaming cache actually hits (fixed key mismatch `ov:10` vs `ov:11`); cached answers replay instantly with sources and followups
- `AI628` Faster AI retrieval: selected pages bounded 2–4, selection timeout capped 4s, live fetch timeout capped 3.5–4.5s and pages fetched concurrently, merged sources trimmed to configured max (3)
- `AI629` Config defaults tuned: `AI_AGENT_FETCH_TIMEOUT_MS` 3500ms, `AI_AGENT_SORT_TIMEOUT_SECS` 12s (documents `.env.example` too)
- `AI630` Minimal decorative SVG shapes layer behind the site (large rings, dashed orbit, arcs, triangles, plus sign, dots) with theme-aware stroke color
- `AI631` Removed all glossy/rectangle card effects globally: no gradients, inset highlights, specular sheen, hover lift or shadows on cards/boxes/buttons; surfaces are transparent hairline glass with backdrop blur

## AJ — Transparent hairline glass UI details (newest)

- `AJ632` Result cards are transparent rounded glass (22px) with a hairline border and no sheen/hover lift
- `AJ633` AI column boxes (AI card, related sites/news, source cards) use the same transparent hairline glass
- `AJ634` Topbar and search box are frosted transparent glass; focus only changes border color
- `AJ635` Section tabs are transparent with a hairline underline and glass active pill
- `AJ636` Buttons are transparent glass pills with no solid fill or gloss; primary/search actions use a light accent tint
- `AJ637` Home cards, stat cards, site tiles, suggest/auth/panel surfaces use flat transparent glass with no hover movement
- `AJ638` Home brand mark is a transparent glass circle, wordmark is solid brand color (no text gradient), chart bars are flat translucent accent, favicons round
- `AJ639` Dark/light glass variables retuned for contrast over the background shapes, removing the old liquid specular highlights

## AK — RTL direction, boxed results chrome, taller AI column, home-like subpages (newest)

- `AK640` Search input direction is explicit: in RTL the placeholder and typing start from the right (and LTR from the left), on home, topbar and AI chat
- `AK641` All pages (results, AI Mode, auth, about, suggest) use transparent page backgrounds so the minimal background shapes are visible everywhere
- `AK642` Results page topbar is now its own floating transparent glass box with rounded corners and page margins
- `AK643` Results page section tabs are a separate floating transparent glass box below the topbar box
- `AK644` Results layout rebalanced: AI column narrowed to 34% on X and stretched to viewport height on Y (sticky), while web results get the wider column
- `AK645` AI column sources render as a vertical stack of taller glass cards for readability inside the narrower column
- `AK646` Shared `PageHero` (glass circle mark + brand-colored title + subtitle) gives About, sign in/up and Suggest pages a home-like but distinct header
- `AK647` AI Mode chat page restyled like home: floating glass sidebar and top bar, centered circular welcome mark, 2-column glass suggestion cards
- `AK648` AI Mode messages use glass cards (assistant bubble + accent-tinted user bubble) and a rounded glass composer
- `AK649` Responsive resets keep the narrower/taller AI column usable: sticky height resets and AI stacks above results below 900px

## AL — 7% smaller site, non-sticky minimal bars, AI column fix, rebuilt crawl-suggestion agent (newest)

- `AL650` Whole site scaled down 7% (`html { zoom: .93 }`) for a denser layout
- `AL651` No sticky/fixed content while scrolling: topbar and results AI column are in normal flow again
- `AL652` Topbar and section tabs sit closer together as two compact minimal glass boxes and scroll away together (no gap/black strip above)
- `AL653` Fixed AI column layout bug: removed forced flex height/min-height/overflow that caused sources and related boxes to overlap or clip
- `AL654` Did-you-mean banner restyled as a clear aligned glass box with a pill-styled suggestion button
- `AL655` Search history/suggestion/account dropdown menus are now nearly opaque (`--menu-bg` .97) with a stronger border and shadow for readability
- `AL656` Crawl suggestion agent rebuilt: user-suggest URLs are claimed first in the next crawl tick (up to 3) and processed immediately after submission
- `AL657` User-suggested URLs now upsert correctly for new sites, new pages on indexed sites, and already-known URLs (previously known domains were rejected)
- `AL658` New `crawl_suggestions` table + `GET /api/v1/suggest-site` returns each user's recent suggestions with live queue status (queued/in_progress/crawled/failed); startup hygiene never drops user-suggest rows
- `AL659` Suggest-site page rebuilt with live status list (auto-refresh every 4s), status badges, auto-crawl-off warning, and immediate refresh after submit

## AM — Compact footer, flush topbar, fast crawl agent (newest)

- `AM660` Home footer sits directly under the content (removed flex push-to-bottom gap) and uses tighter padding/link spacing
- `AM661` Results page bottom padding and footer spacing reduced so the footer is compact and close to the results
- `AM662` Topbar is flush with the top edge with no margin strip/gap above it (rounded bottom corners only)
- `AM663` Crawl tick persistence is light: compact single-line docs.json write plus incremental SQLite upsert of only changed docs (no full docs-table rewrite per tick)
- `AM664` Auto-crawl skips heavy outlink frontier seeding while pending queue >= 150 or when a user suggestion is waiting
- `AM665` Crawl-suggestion agent processes submitted URLs within seconds and indexes them for search immediately
- `AM666` Char n-gram semantic index bounded to title/headings/meta + first 1200 body chars per doc (huge build time and RSS reduction)
- `AM667` Association learning bounded to the first 2500 body chars and topic profiles to 1500 chars per doc
- `AM668` Index rebuild tokenizes each field once and reuses tokens for postings, field lengths and phrase checks; sentence passages capped to the first 4000 body chars
- `AM669` Duplicate full store sync removed from the crawl tick; save_docs split into write_docs_json + sync_store helpers

## AN — Full-viewport ambient glow & animated AI answer expansion (newest)

- `AN670` Ambient background glow drawn on a fixed inverse-zoomed layer so it reaches the true viewport bottom with html zoom and leaves no dark strip
- `AN671` Background shapes layer sized to the full viewport as well, staying attached to the bottom of the page/footer while loading
- `AN672` AI Overview story 'More' button expands remaining paragraphs with a smooth animated height + fade + slide-down transition
- `AN673` Extra answer paragraphs render in a collapsible block below the lead paragraph so the answer grows and pushes content below smoothly
- `AN674` Expand toggle switches label between بیشتر/More and کمتر/Less with a rotating chevron icon
- `AN675` AI Overview card exposes expanded state and keeps related sites/news boxes flowing down smoothly as the answer opens
- `AN676` Expand/collapse control stays keyboard-accessible with localized aria-labels and inline follow-up chat preserved
- `AN677` Root layering keeps the fixed ambient layer behind transparent app pages and beneath the background shapes
- `AN678` Expanded AI answer text is rendered from markdown per paragraph slice, preserving the lead summary while revealing the rest
- `AN679` Animation respects the flat transparent glass styling with no gradients/shadows added to the new surfaces

## AO — Stronger AI-independent search algorithm + collapse button fix (newest)

- `AO680` Intent detection reads raw query words (چیست/چطور) instead of only scoring terms
- `AO681` Definition-intent reranking boosts defining titles and demotes noisy commercial/listing titles
- `AO682` How-to intent reranking favors tutorial titles/headings/URLs
- `AO683` Transactional intent reranking strengthened for price/buy/download affordances
- `AO684` Zero-result typo recovery executes corrected query automatically offline
- `AO685` Corrected queries recompute terms for snippets/highlights and expose did_you_mean
- `AO686` All new relevance layers run in Index::search with AI agents disabled
- `AO687` Regression tests for definition/how-to intent ranking
- `AO688` Fixed «کمتر» collapse button width so label/chevron are not clipped; upward chevron when expanded
- `AO689` Collapse button clickable area matches its visible pill


## AP — Crawl scale-up, memory budget & continue-chat seeding (newest)

- `AP690` Crawler scale-up: default role-split pool raised from 20 to 64 concurrent async workers (20 new-site / 32 main-section / 12 misc-page), env-clamped up to 256
- `AP691` Auto-crawl cadence raised: default interval 10s and batch equals the full worker pool instead of 4 URLs/min, with user-suggested URLs still claimed first
- `AP692` Persistent Persian seed frontier `seeds/persian-sites.txt` + `persian-sites-extra.txt` + `persian-sites-more.txt` (9,508 .ir/Persian candidates from curated lists, Wikidata and discovered outlinks) auto-refills the crawl queue when it runs low
- `AP693` Seed and internal-page candidates prioritized for Persian/.ir domains, demand gaps, domain productivity and round-robin per-domain caps
- `AP694` Memory cap: stored document bodies truncated to 6,000 chars instead of 100,000 (extraction + index load)
- `AP695` Memory cap: stored outbound links truncated to 120 per document, cutting docs.json/SQLite bloat
- `AP696` Memory cap: HTTP response bodies capped at 2MB per worker before HTML parsing
- `AP697` glibc `malloc_trim(0)` after each index swap/tick returns freed arenas to the OS, keeping 24/7 RSS inside the 4GB budget
- `AP698` SQLite WAL checkpoint switched to `TRUNCATE` after each crawl model save
- `AP699` `robots.txt` fetch bounded to 1.8s and treated as no rules on timeout
- `AP700` Crawl failure reasons persisted in `crawl_queue.last_error` (with lightweight migration)
- `AP701` Transient failures (timeouts, connection reset, 5xx/429, rate limits, DNS) requeued once at 0.9x priority; dead/blocked/duplicate pages stay failed
- `AP702` Auto-crawl batch shares `crawler::http_client()` with standalone crawler, 12s client / 15s task budget, removing divergent client config
- `AP703` Continue-chat seeding: `POST /api/v1/ai/threads` accepts optional `messages[]` (role/content/sources) and derives a title, creating a thread with the original question + AI Overview answer
- `AP704` Results-page «ادامه در AI Mode» seeds an AI Mode thread from the current AI Overview answer and sources instead of opening a fresh chat
- `AP705` Inline follow-up chat in the expanded AI Overview seeds the same thread and sends the follow-up inside it
- `AP706` AI Mode thread boot handles `/ai?thread=<id>&q=<follow-up>`: opens seeded thread then sends follow-up in that same thread
- `AP707` Continue-chat falls back gracefully to a normal `/ai?q=` entry if thread seeding fails
- `AP708` Crawl queue batch seed inserts run in one SQLite transaction and preserve existing state via `INSERT OR IGNORE`
- `AP709` Tests cover transient-only retry logic, attempt limits, config defaults, and expanded feature catalog
- `AP710` HTTP client switched from rustls to native-tls/OpenSSL so Persian sites using legacy CBC TLS cipher suites are crawled successfully instead of failing with `error sending request`
- `AP711` Crawler accepts self-signed and hostname-mismatched TLS certificates (public HTML only); detailed TLS error chains stored in `crawl_queue.last_error`

## AQ — Wave-500 concurrent crawler & page-by-page Persian web expansion (newest)

- `AQ712` Wave-500 distinct-site claim: `Store::queue_next_wave` uses a SQL `ROW_NUMBER() OVER (PARTITION BY domain)` window to claim one URL per domain first, so a wave of 500 simultaneous requests reaches up to 500 different websites before touching a second page of any site (top-up cap 4 URLs per site per wave protects small hosts)
- `AQ713` New pure module `src/wave.rs`: `site_key` normalization plus `wave_order` round-robin site interleaving that maximizes distinct sites in the initial in-flight window and keeps same-site pages in later rounds without dropping items
- `AQ714` Default crawler pool raised to 500 concurrent async workers (150 new-site / 250 main-section / 100 misc-page, env clamp 1024; `CRAWLER_WORKERS` scales a 30/50/20 split) and auto-crawl batch clamp raised to 1024
- `AQ715` Sliding-window dispatcher: `auto_crawl_tick` keeps up to `wave_lanes=500` requests in flight and immediately spawns the next queued job whenever any fetch completes, eliminating barrier/head-of-line blocking by slow Persian hosts
- `AQ716` Immediate page-by-page recursion: `crawler::discover_frontier_links` extracts same-host unindexed links from every accepted page (junk/tag/utility/asset/query traps filtered) and queues them as `page` jobs at depth+1, with main-section and news paths prioritized
- `AQ717` New external host discovery from every fetched page: up to 4 unseen crawlable external hosts per page are queued as homepage jobs (high priority for `.ir`) so crawling expands across the Persian web continuously instead of waiting for seed refills
- `AQ718` Generic transactional `Store::queue_enqueue_many` inserts discovered page/host rows with explicit depth/priority/source; discovery is bounded to 4,000 rows per tick with an 80,000 pending frontier soft cap
- `AQ719` Streaming HTTP body reader `crawler::read_body_limited` reads response chunks and stops at `MAX_RESPONSE_BYTES` (1,000,000) instead of buffering the full response; extracted bodies are truncated to 6,000 chars inside the crawler before 500 results are held in memory
- `AQ720` HTTP client tuned for 500 concurrent sites: async `hickory-dns` resolver (no 500 blocking getaddrinfo threads), 18s request timeout, 8s connect timeout, `pool_max_idle_per_host(1)`, 30s idle timeout and `TCP_NODELAY`; auto-crawl task budget 22s
- `AQ721` Tests cover Wave-500 distinct-domain claiming (including top-up when fewer sites exist), `wave_order` distinct-site windowing, `site_key` normalization and deep-page/external-host discovery filtering
- `AQ722` Site served on port 80 through a persistent Docker socat proxy forwarding to the unprivileged Begard process on `127.0.0.1:5000` (port <1024 cannot be bound directly by uid 1000)
- `AQ723` Crash/restart recovery: `Store::queue_reset_in_progress` returns rows left `in_progress` by an interrupted crawl cycle to `pending` at the start of every auto-crawl tick, so no frontier URL is stranded
- `AQ724` Seeding quotas bounded for the 500-worker pool (new-site 50–900, main-section 80–1200, misc 40–600 per tick) and transient retry widened to `attempts<4` with up to 500 requeues/tick so slow/failed sites recover without flooding the queue
- `AQ725` Congestion-adaptive Wave-500 dispatch (`wave::AdaptiveWindow`): an AIMD in-flight window starts at 32, ramps by +8 every 8 healthy completions toward the 500-lane ceiling, and backs off 25% on connect timeouts so constrained home links/NATs still index reliably; the window persists across ticks and is exposed as `adaptive_window` in `/api/v1/crawler`
- `AQ726` Chunked discovery flush: discovered page/new-host rows are enqueued in batches of 128 while the wave is still in flight (bounded to 4,000 rows/tick and the 80,000 frontier soft cap), so page-by-page recursion starts before all 500 URLs finish
- `AQ727` Persian-web focused discovery & page priority: immediate internal page links rank 1350–1660 (above 1000–1200 seeds) so deep pages are claimed in the next wave, new external hosts are limited to `.ir` plus a curated list of major Persian sites on global TLDs (rejecting foreign widgets/social/CDN hosts), and new `.ir` hosts rank 2600
- `AQ728` AI reliability: transparent 429/503 retry honoring `Retry-After` or the provider's "reset after Ns" message (up to 2 retries), natural extractive fallback without scaffold headers/footers when the LLM is truly unavailable, and punctuation-only chat messages get a clarification reply instead of repeating the previous answer

## AR — Full crawl-management control plane: CLI, TUI & admin web panel (newest)

- `AR729` `crawl_admin.rs` control plane: persisted `CrawlControl` JSON (`crawl_control_v1`) in `crawl_meta` with pause, auto_enabled, tick interval, batch, window override, max pending, max discovery rows, recrawl and follow-discovery switches plus allow/block domain lists
- `AR730` `CrawlControlPatch` partial updates with normalization/clamping (interval 5..86400s, batch <=1024, window <=4096, discovery rows <=20000) and domain-pattern cleanup (lowercase, scheme/path/wildcard/`www.` stripped, deduped)
- `AR731` Allow/block policy with exact + subdomain matching and block precedence, enforced inside SQL queue claims so filtered rows are never claimed and cannot starve a wave (`policy_where` in `store.rs`)
- `AR732` Admin URL ingestion parser: free-form whitespace/comma/newline input, bare domains get `https://`, http(s)-only, SSRF/private/local host rejection, canonicalization, dedupe and human-readable skip reasons
- `AR733` Frontier explorer `Store::queue_search`: status/source/domain/text filters, sort by priority/updated/attempts/url/domain, count + pagination, full `QueueRow` result
- `AR734` Admin queue actions: add (insert or reactivate keeping in-progress rows), requeue, boost, set priority, set depth, delete, delete/requeue by domain/subdomains, clear by status, reset in-progress, drop already-indexed domains
- `AR735` `crawl_audit` table (timestamp, actor, action, detail) recording control changes, queue actions, ticks, purges and suggestions from web panel, CLI and TUI
- `AR736` Admin REST API `/api/v1/admin/crawl/*`: status aggregate, queue search, add, action, control patch, tick, export, audit and purge-domain
- `AR737` Live control wiring: `start_auto_crawler` polls every second against persisted control so pause/resume, auto on/off, interval and batch apply without restart; tick honors window override, max pending, recrawl and follow-discovery limits
- `AR738` Force tick endpoint/action overriding admin pause (409 when paused without force), effective batch = request → control → worker pool; audit entry recorded
- `AR739` Queue export as filtered CSV (quoted, download header) or JSON
- `AR740` Purge-domain endpoint/CLI/TUI: removes domain/subdomains from frontier and/or rewrites `docs.json`, SQLite mirror and in-memory index under the crawl lock, invalidating homepage cache
- `AR741` Optional shared-secret admin gate: `BEGARD_ADMIN_TOKEN` via `X-Admin-Token` or `?token=` for `/api/v1/admin/*` (open when unset)
- `AR742` CLI `crawl-admin` (alias `admin`): status, queue, add, requeue/retry, boost, delete, set-depth, delete-domain, requeue-domain, purge-domain, retry-failed, clear-failed, clear-crawled, reset-in-progress, drop-indexed, pause, resume, control, audit, export and tick over HTTP
- `AR743` Tabbed ratatui crawl console: Dashboard, Queue explorer, Controls editor, Domains, Audit/Suggestions and corpus Search with confirmations and activity log
- `AR744` TUI live server integration: background `/api/v1/crawler` ping and threaded async tick trigger (normal/forced), periodic refresh
- `AR745` React admin panel at `/admin/crawl` (also `/admin`), reachable only via its private URL: live status cards, pause/resume, auto toggle, tick/force tick, export
- `AR746` Admin Frontier tab: add-URLs box (priority/depth/source/immediate tick), filters, pagination, checkboxes + bulk requeue/boost/delete, row actions, reset in-progress, drop indexed, CSV/JSON export
- `AR747` Admin Controls tab (toggles, interval, batch, window, max pending, discovery rows, allow/block lists, save live, revert), Domains tab (requeue, queue-only delete, full purge), Audit & Suggestions tab
- `AR748` Flat transparent hairline-glass admin styling with status pills, responsive tables and Persian-first labels; catalog section AR plus tests for control persistence, patch semantics, domain policy, URL parsing, queue search/actions, audit log and DB-level allow/block claims
- `AR749` Password-protected admin: `/admin`, `/admin/crawl` and `/api/v1/admin/*` require the admin password (default `26mio`, override with `BEGARD_ADMIN_PASSWORD`) via HTTP Basic auth (browser prompt; same-origin fetch reuses credentials), `X-Admin-Token` header, or `?token=` query; unauthorized requests get 401 + `WWW-Authenticate` (and a Persian/English hint page for `/admin`); CLI and TUI tick send the default password automatically
- `AR750` Admin panel is unlisted: no public page (home, results, AI, about, footer, header or menus) links to `/admin` or `/admin/crawl`; crawl management is reachable only by typing the private URL and entering the admin password


## AS — Refined indigo palette, keyless web-search discovery & admin toggle (newest)

- `AS751` Refined default color palette: cool paper neutrals (`#fbfbfd`, slate ink) with indigo/lapis accent `#5b54d6` and teal/peach ambient glow replacing the old amber/brown default; dark theme uses indigo-tinted surfaces with accent-derived brand colors via `color-mix`
- `AS752` Settings accent swatches harmonized (Indigo default, Blue, Rose, Emerald); CSS variables/tints updated and legacy localStorage `amber` normalized to Indigo
- `AS753` `web_discovery.rs` built on the keyless Rust `ddgs` crate (no API keys/accounts): `DiscoveryConfig` reads `DISCOVERY_INTERVAL_SECS` (600), `DISCOVERY_DAILY_LIMIT` (90), `DISCOVERY_RESULTS` (10), `DISCOVERY_TIMEOUT_SECS` (25) and `DISCOVERY_BACKEND`; `.env` reloaded each cycle
- `AS754` Discovery query planner: user gap queries first, then popular searches, then 54 curated Persian topics rotating by persisted cursor
- `AS755` Result filtering/dedupe: http(s), crawlable non-junk hosts, allow/block domain policy, asset/trap/utility rejection, canonicalization and per-response dedupe
- `AS756` Keyless backend chain via `ddgs` `TextBackend`: auto = Yandex → Yahoo → Brave → Startpage → Mojeek → Wikipedia → Grokipedia → DuckDuckGo HTML/Lite/Instant Answer, 12s per-call/overall timeouts, explicit single-engine choice, and `google`/`all` rejected (never Google, never any paid API)
- `AS757` Throttle + daily query cap persisted under `discovery_*` `crawl_meta` keys (attempt, quota day/used, cursor, totals, last query/error); legacy persisted `google_enabled` control loads via serde alias into `discovery_enabled`
- `AS758` Server wiring: background loop polls `discovery_enabled` every 5s and runs keyless search in its own task (never blocking the crawl wave); URLs queued as `web-discovery` source at priority 1800 for regular crawl/extract/index; manual force run ignores interval/pause/toggle but keeps daily quota; audit-logged
- `AS759` Admin panel keyless web-search discovery card (no API-key fields): live on/off switch, Run discovery now button, backend/quota/interval/last-query/last-run/totals/last-error; controls-tab checkbox + Quick control row; status API `discovery` block and `POST /api/v1/admin/crawl/discovery/run`
- `AS760` CLI/TUI/config + Python parity: `crawl-admin control --discovery on|off`, `crawl-admin discovery [--run]`, TUI `discovery_enabled` control, `DISCOVERY_*` `.env.example` docs, persisted `discovery_enabled` in `CrawlControl`/`CrawlControlPatch` (default off), plus Python `web_discovery.py` (Python `ddgs` package, same planner/filter/quota) wired into `crawler_first.py`/`crawler.py` behind `DISCOVERY_ENABLED=1`


## AT — Relevance-triggered external web-search rescue in AI sorting (newest)

- `AT761` AI sorting relevance assessment: `ai_sort::build_sort_messages` exposes the optional `external_web_search(query)` tool and asks the model to judge whether the local first page is genuinely relevant; `SortAssessment` adds `page_relevant`, `search_query` and `reason`; tolerant `parse_assessment` handles tool actions, wrapper keys, zero-based indices, URLs and nested arguments and stays backward compatible with plain `{"order":[...]}`
- `AT762` Deterministic fallback `ai_sort::heuristic_relevance` flags off-topic first pages when the model is unavailable or omits `page_relevant` (single-term queries need a title/domain/URL match; multi-term queries need half the subject tokens or strong snippet consensus); `assess_candidates` returns the assessment, LLM flag and error
- `AT763` Relevance-triggered external rescue (`src/search_rescue.rs`): when AI sorting marks local results irrelevant (or local search has zero hits), the server calls keyless `web_discovery::search_web` (ddgs, no Google/API keys) using the model's `search_query` hint or the operator-stripped query; explicit `site:`/`domain:`/`host:` queries are never escalated
- `AT764` Rescue result selection: `pick_unindexed` skips already-indexed URLs, prefers one page per domain for broad coverage, then fills remaining slots from ddgs order up to `AI_AGENT_RESCUE_MAX_PAGES`
- `AT765` Concurrent rescue crawling: `crawler::crawl_url` fetches selected pages concurrently with `AI_AGENT_RESCUE_TIMEOUT_SECS`; failed URLs are queued in the crawl frontier as `web-discovery` source at priority 1800 for background retry
- `AT766` Incremental live indexing: `Index::add_docs` appends brand-new documents without a full ~16k-doc rebuild (postings, field lengths, n-gram semantic layer, sentences, title phrases, host labels, topics, quality/date/low-value flags, authority); duplicates/empty docs skipped
- `AT767` Race-safe persistence: `persist_lock` serializes docs.json writes and index swaps across auto-crawl, reload, manual crawl/index-site, purge and rescue; streaming `write_docs_json`; auto-crawl merges rescue additions missing from its older snapshot via `missing_docs` and upserts only changed + merged docs
- `AT768` `run_search` rescue loop: zero-hit searches and AI-sort negative verdicts trigger at most one rescue round, re-run local search over the refreshed index, re-run AI sorting over the new results, and return `SearchOut.web_rescue` metadata (`used`, `query`, `external_results`, `attempted`, `indexed`, `queued`, `sources`, `error`, `skipped`, `took_ms`); cache key bumped to `sort:v2`
- `AT769` Config/docs: `AiConfig` adds `rescue` (`AI_AGENT_RESCUE_ENABLED`, default true), `rescue_max_pages` (`AI_AGENT_RESCUE_MAX_PAGES`, default 6), `rescue_timeout_secs` (`AI_AGENT_RESCUE_TIMEOUT_SECS`, default 10), exposed via `public_info` and `.env.example`
- `AT770` Results page rescue notice: `WebRescueOut` type and a glass status banner (Persian/English) showing indexed page count/query or failure/no-new-pages state; tests for relevance parsing, heuristic relevance, rescue query/selection/merge helpers and incremental `add_docs`


## AU — Live feedback: like/dislike logging, external top-20 crawl & agent improvement (newest)

- `AU771` Live feedback widget on the results page: Persian-first «از نتایج راضی بودید؟» / «Were you satisfied with the results?» with Like and Dislike pill buttons, sending/thanks/error states, accessible status roles, and mobile wrapping (shown on all/news sections including empty results)
- `AU772` CSV user log at `<data>/live_feedback.csv`: append-only rows with `timestamp,user_key,query,vote,page,section,result_count,results,external_query,external_results,crawler_added,attempted,indexed,improved,agent_used_llm,agent_page_relevant,error,took_ms`; ISO-8601 UTC timestamps, RFC-4180 quoting, single header write, feedback mutex serialization; `GET /api/v1/live-feedback` lists the caller's recent rows
- `AU773` Like flow: `POST /api/v1/live-feedback` with `vote=like` logs the vote immediately without external search or agent work and returns `refresh=false`
- `AU774` Dislike flow: logs the vote plus the displayed result snapshot (JSON in the `results` column; client-supplied or reconstructed from local top 10) and responds with external/queue/index/agent metadata
- `AU775` Top-20 crawler DB ingestion: keyless `ddgs` external search (20 results, never Google/API keys) adds up to 20 top results to `crawl_queue` with source `live-feedback` and priority 2300; existing rows boosted, crawled/indexed rows marked crawled, failed picks requeued pending
- `AU776` Immediate indexing & persistence: unindexed picks crawl concurrently, are appended via `Index::add_docs`, streamed to `docs.json` + SQLite under `persist_lock` (auto-crawl merge-safe), invalidate homepage cache and audit-log `live-feedback`
- `AU777` Agent improvement pass: `improve_search_with_agent` clears the rescue cooldown, rebuilds up to 50 refreshed candidates, asks the AI sorter (`ai_sort::assess_candidates`, LLM + heuristic fallback) to improve ordering, and stores the full `SortAssessment` in the `sort:v2` cache (model + query + URL hash)
- `AU778` One-refresh UX: dislike stores a one-shot `sessionStorage` boost marker and reloads the page once; the reloaded search sends `ai_sort=1` even when the saved AI sort preference is off, applies the cached improved ordering and shows a feedback-boost banner
- `AU779` Pure module `src/live_feedback.rs`: CSV escape/parse/append/read, ISO-8601 UTC formatter, result sanitization (cap 50, dedupe, truncation), external query cleanup with site-filter fallback, unit tests
- `AU780` Wiring/tests/catalog: routes, `AppState.feedback_lock`, `Store::delete_ai_cache`, shared sort-candidate/cache-key helpers reused by `run_search`, React `LiveFeedbackOut` type/widget/CSS, section AU (total 780) and tests for CSV roundtrip/timestamps/like-vs-dislike/sanitize/query cleanup


## AV — Strict Google-level result sorting, 20–30 result external rescue, unified background agents & cache clearing (newest)

- `AV781` Strict deterministic Google-level quality gate (`ai_sort::heuristic_quality` / `QualityReport`): checks result count against `AI_AGENT_RESCUE_MIN_RESULTS` (default 5), subject-term coverage in title lead/site identity/URL (not incidental body/footer mentions), top-1 relevance, top-5 relevant ratio, strong-result count, domain diversity and a score bar; sparse or weak result pages always trigger external search + crawl/index rescue even when an LLM verdict was optimistic
- `AV782` Stricter LLM sorting rubric: `build_sort_messages` demands Google-level relevance (top 1/3 directly about the subject, intent fit, at least 5 genuinely useful results, no spam/echo pages) and emits `quality_ok`; `parse_assessment` turns `quality_ok:false` into `page_relevant:false` and triggers external search; `heuristic_assessment` supplies deterministic order/relevance fallback
- `AV783` Larger external search supply: `web_discovery` defaults raised to 30 results per query (`DEFAULT_RESULTS_PER_QUERY=30`, `MAX_RESULTS_PER_QUERY=30`, `DISCOVERY_RESULTS` clamp 1..=30) and 45s timeout (`DISCOVERY_TIMEOUT_SECS` default 45); rescue requests at least 20–30 external results via `max(rescue_max_pages, 20).min(30)` regardless of lower `DISCOVERY_RESULTS`
- `AV784` Rescue crawl budget and crawler frontier supply: `AI_AGENT_RESCUE_MAX_PAGES` default 24 (clamp 1..=30), `AI_AGENT_RESCUE_TIMEOUT_SECS` default 12 (clamp 3..=45); `perform_web_rescue` queues every selected external result (up to 24) into `crawl_queue` as source `web-discovery` priority 1800 (reactivating failed rows), crawls concurrently, marks successful pages crawled and keeps failures pending; live feedback now requests 30 external results
- `AV785` Deterministic sorter fallback with all LLMs off: `run_search` and `improve_search_with_agent` no longer error when the search agent or AI sorting is disabled; they run `heuristic_assessment` + `heuristic_quality` + keyless external rescue with `used_llm=false`; cache keys bumped to `sort:v3`, rescue cooldown to `rescue-cd:v2`, AI Overview prefix to `ov:12:`
- `AV786` AI answer external rescue when local evidence is sparse: `retrieve_for_ai_live` checks local retrieval sufficiency and candidate count (`< rescue_min_results`) and unless explicit URLs were supplied or the query is cooling down, emits a `rescuing` SSE progress stage, runs `perform_web_rescue`, re-runs local retrieval and top-50 candidate building after new pages index, or sets a cooldown when nothing was added
- `AV787` Unified background-agent registry (`src/agents.rs`): `AgentSpec`/`AgentRunStatus`/`AgentView`/`AgentRegistry`/`specs` cover `crawler`, `discovery`, `result-sort`, `sorter` and `finder-helper` (the chat/summary AI agent is intentionally separate) with shared enabled/interval/llm_optional/deterministic_fallback metadata; `GET /api/v1/agents` returns specs + live runs/summary/error, admin status includes `agents`, and all loops mark start/finish
- `AV788` Unified result-quality/sorting background agent: `ResultAgentConfig` (`RESULT_AGENT_ENABLED` default false, interval 180s, max_queries 3, weak_hits 3) with `Store::weak_queries` scanning recent low-hit queries, skipping `site:` operators and cooldowns, running keyless rescue/crawl/index, audit-logging improvements and updating the shared registry; `start_background_agents` unifies all non-chat starters; admin force-run `POST /api/v1/admin/agents/result-sort/run`, CLI `crawl-admin result-agent [--run]` and top-level `result-agent`
- `AV789` AI cache clearing & rescue-banner removal: `Store::clear_ai_cache`/`ai_cache_count`, `POST /api/v1/admin/crawl/cache/clear`, CLI `crawl-admin clear-cache` / `begard clear-cache`, admin status `ai_cache_rows` and cache version bumps; Results page rescue status banner removed entirely, feedback-boost banner only uses `out.ai_sorted` and the model tag is `.boost-tag`; persisted `ai_cache` cleared on deploy
- `AV790` Optional-AI fallbacks for every agent + docs/tests: disabled finder-helper deterministically persists the preferred-model sorter/index-management suggestion without network, disabled sorter keeps translation/keyless topics rebuild fallback, result-sort runs with all LLMs off; CLI `--result-agent`/`--no-result-agent`, `.env.example` `RESULT_AGENT_*`/`AI_AGENT_RESCUE_*`/`DISCOVERY_RESULTS=30` docs, feature section AV (total 790) and 204 passing Rust tests covering the quality gate, rescue defaults, unified agent specs/registry and config defaults


## AW — Safe Search, admin-locked optional AI feature flags, frontend/admin controls & repo cleanup (newest)

- `AW791` Deterministic multilingual Safe Search classifier (`src/safe_search.rs`): weighted Persian/English adult, porn, violence and immorality signals across domain, URL, title and body; thresholded `classify_parts`/`classify_doc`, bulk backfill helper and unit tests
- `AW792` Index-level Safe Search: `Doc.unsafe_flag` (serialized as `unsafe`, serde default false) with backfill on load, `Index::search_safe` filters unsafe docs through the search/suggest paths, `Index::add_docs` classifies newly added documents, `docs_mut` accessor updates tags without rebuilding the index
- `AW793` SQLite persistence for unsafe tagging: `docs.unsafe` column + migration, load/sync/upsert coverage, `Store::mark_docs_unsafe`, `Store::sync_unsafe_flags`, `Store::unsafe_doc_count` and startup sync so unsafe tags survive restarts and feed admin counts
- `AW794` Admin Safe Search lock and live optional feature flags: `CrawlControl`/`CrawlControlPatch` `safe_search_forced` plus optional `search_agent`, `ai_sort`, `web_fetch`, `rescue`, `sorter_agent`, `finder_helper_agent`, `result_agent` overrides; `double_option_bool` lets JSON `null` reset an override to the server startup default while omitted fields stay unchanged; persisted in `crawl_control_v1`
- `AW795` Safe Search request resolution and public config: `parse_safe_search_param`, `AppState::resolve_safe_search` (admin forced ON wins; otherwise user choice with default ON), `SearchParams`/`SearchOut.safe_search`, safe `local_search_pass`/`run_search`, SSR results filtering, `GET /api/v1/search-config`, and `/api/v1/ai/status` + admin status/control effective flags, `safe_search_forced` and `unsafe_docs`
- `AW796` AI sorting Safe Search awareness: Safe Search rules + `unsafe_indices` in the sorting prompt, tolerant parsing (1-based/0-based numbers, URLs, objects), deterministic classifier merge via `detect_unsafe_candidates`, heuristic unsafe flags, exclusion of unsafe candidates from safe orders (`apply_order_excluding`), unsafe tagging persisted to live index/docs.json/SQLite with safe-keyed `sort:v4` caching and `SortOut.unsafe_order`
- `AW797` Safe Search in external discovery, rescue and AI answers: `web_discovery::search_web` passes ddgs SafeSearch On/Off and `parse_results_safe` drops unsafe results in safe mode; rescue live feedback, AI retrieval/live fetch and search tool all respect the effective flag; AI Overview cache keys include safe/open (`ov:13:`)
- `AW798` Live background-agent flag polling with safe defaults: result-agent, sorter-agent and finder-helper loops always run and poll effective admin overrides every 5 seconds; chat/summary AI agent gating respects effective `search_agent`; background rescue uses Safe Search ON; every disabled agent keeps its deterministic fallback
- `AW799` Frontend Safe Search and admin settings: Settings Safe Search toggle (persisted `prefs.safeSearch` default true, disabled with lock hint when admin forces it), `safe_search` sent on search/news/AI Overview/AI Mode/live-feedback requests, `AiStatusProvider` exposes `safeSearchForced` + effective flags, admin overview Safe Search card with unsafe doc count, Controls tab forced checkbox + 7 tri-state optional AI flag selects, and `/api/v1/home` filters unsafe docs
- `AW800` CLI/TUI parity, tests and catalog: `crawl-admin control --safe-search-forced on|off` and tri-state `--search-agent`/`--ai-sort`/`--web-fetch`/`--rescue`/`--sorter-agent`/`--finder-helper-agent`/`--result-agent on|off|default`, `print_control` and TUI Controls editor fields, seed fallback cleanup, feature catalog section AW (total 800) and Rust tests for classifier, index filtering, store unsafe roundtrip, admin tri-state patches, AI-sort unsafe parsing/exclusion and external-result filtering
