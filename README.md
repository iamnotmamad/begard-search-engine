# بگرد · Begard

**A Persian-first, multilingual, self-hosted search engine — Rust core, SQLite store, React SPA.**

[![CI](https://github.com/iamnotmamad/begard-search-engine/actions/workflows/ci.yml/badge.svg)](https://github.com/iamnotmamad/begard-search-engine/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/core-Rust-orange.svg)](Cargo.toml)
[![UI](https://img.shields.io/badge/UI-React%2019%20%2B%20TypeScript-149eca.svg)](web)

Begard (بگرد, “search”) crawls the Persian and multilingual web, builds an in-memory
full-text + semantic index, and serves a fast RTL search experience with an optional
grounded AI answer agent, AI result sorting, Safe Search, live feedback learning and a
full crawl-management control plane.

Everything runs from a single Rust binary plus a static SPA bundle. No external search
API, no Google API keys, no external database — the live corpus, frontier, learned
lexicon and caches live in local files and SQLite.

<p align="center">
  <img src="docs/screenshots/v2-home.png" alt="Begard v2 Persian search homepage (RTL glass UI)" width="900">
</p>

---

## v1 vs v2

Begard **v1** was the original Python/Flask prototype (removed from the tree, still
available in git history at commit `cfd287c`). Begard **v2** is a complete rewrite:
a Rust/Axum core, SQLite WAL store, React 19 + TypeScript SPA, optional AI agents,
Safe Search and a full crawl-management control plane.

<p align="center">
  <img src="docs/screenshots/v1.png" width="48%" alt="Begard v1 legacy Flask interface">
  <img src="docs/screenshots/v2-results.png" width="48%" alt="Begard v2 Rust + React search results">
</p>
<p align="center"><sub>Left: legacy Begard v1 (Python/Flask) · Right: Begard v2 (Rust + Axum + React SPA)</sub></p>

| Area | Begard v1 (legacy) | Begard v2 (current) |
|------|--------------------|---------------------|
| Backend | Python 3 + Flask app (`app.py`), Jinja templates | Rust 2021 + Axum async server, single release binary |
| Frontend | 2 server-rendered HTML templates with vanilla JS/CSS | React 19 + TypeScript + Vite SPA, Persian-first RTL glass UI, light/dark themes, mobile layout |
| Search & ranking | Basic indexed-page search | BM25F + semantic char n-grams, lexicon/synonyms, learned edges, operators (`site:`, exact phrase, `intitle:`, `filetype:`, `lang:`, dates), MMR diversity, sitelinks, query-intel facets |
| Crawler | Script crawler reading `feeds/urls.txt` (`crawler.py`, `crawler_first.py`) | Role-split 500-worker adaptive wave crawler with robots.txt, sitemaps, feeds, trap/canonicalization filters and SQLite frontier |
| Discovery & rescue | Manual URL lists | Keyless `ddgs` web discovery (no Google/paid API), 20–30 result external search, automatic rescue crawl up to 24 pages |
| Storage | Basic SQLite database | SQLite WAL + `docs.json` mirror, HTTP cache, crawl queue/audit/suggestions, accounts/sessions, AI cache, threads/notebooks, live-feedback CSV |
| AI | None | Optional grounded AI Overview/AI Mode (SSE streaming), AI result sorting with strict quality gate, sorter/finder-helper/result-sort agents — all off by default with deterministic fallbacks |
| Safe Search | None | Deterministic multilingual classifier, `unsafe` tags in SQLite + `docs.json`, admin lock and user toggle, filtering across search/suggest/home/AI/fetch/sort/discovery |
| Admin & operations | No admin UI; run scripts manually | Unlisted `/admin/crawl` panel (live controls, Safe Search lock, tri-state agent flags, queue/domains/audit), `begard-tui` ratatui console and `begard-bench` ladder CLI |
| Security | Basic local Flask app | Constant-time admin auth (fail-closed), SSRF-safe DNS resolver + redirect policy, CSP/security headers, HttpOnly/SameSite/Secure cookies, traversal guards, TLS verification on by default |
| Tests & CI | No test suite or CI | 225 Rust unit tests, GitHub Actions for Rust + SPA, 800-entry feature catalog |
| Layout | `app.py`, `crawler.py`, `templates/`, `static/` at root | `src/` (Rust), `web/` (SPA), `seeds/`, `bench/`, `scripts/`, `docs/screenshots/` |

---

## Features

### Search & ranking
- **Persian-first tokenizer** — Arabic→Persian letter folding, harakat/tatweel and ZWNJ
  handling, Persian/Arabic digit folding, light stemming, joined/split forms.
- **BM25F core** with title/meta/heading/body weights, semantic synonym concepts,
  char n-gram cosine recall, learned association edges (PMI × conditional probability),
  MWMBl-inspired match features, ordered-bigram / proximity bonuses, title coverage and
  domain-diversity (MMR) reranking.
- **Query operators** — `site:`, `domain:`, `host:`, `-site:`, `"exact phrase"`,
  `-exclude`, `intitle:`/`title:`, `inurl:`, `filetype:`/`ext:`, `lang:`,
  `before:`/`until:`/`after:`/`since:`, `topic:`/`cat:`.
- **Sections** — All, News (real dated articles, newest-first), Sites, AI Mode.
- **Suggestions, spell correction, query intelligence** — intent/language/topic
  detection, transliteration, facets, related searches, filters and history.
- **Narrowing & pagination**, sitelinks for navigational queries, dark mode,
  bilingual Persian/English RTL UI in a glass-style React SPA.

### Crawling & indexing
- **Persistent frontier** in SQLite (WAL) with retries, priorities, crawl modes and
  domain policy (allow/block).
- **500-site adaptive wave crawler** — one URL per domain per wave, AIMD concurrency
  window, page-by-page link discovery and recursion, immediate indexing.
- **Polite & smart** — robots.txt (`Crawl-delay`, `Allow`/`Disallow`, sitemaps),
  RSS/Atom feeds, nested sitemap indexes, canonical/`noindex` handling, near-duplicate
  detection (SimHash/Jaccard), per-URL HTTP cache and adaptive recrawl schedules.
- **Persian web seeds** in `seeds/` plus a **keyless web-search discovery** cycle
  using the [`ddgs`](https://crates.io/crates/ddgs) crate (Yandex, Yahoo, Brave,
  Startpage, Mojeek, Wikipedia, DuckDuckGo… never Google or paid APIs).
- **Deep site indexer** (`begard index-site`) and on-demand crawl APIs.

### AI (all optional, deterministic fallbacks when off)
- **AI Overview & AI Mode chat** — streaming answers grounded on a retrieval pipeline
  (`ai_pipeline`), the `search_begard` tool and optional SSRF-guarded `web_fetch`.
- **AI result sorting** — strict Google-level quality gate; sends the top 50 results to
  an OpenAI-compatible model (or a deterministic heuristic fallback) and asks for a
  relevance verdict; weak/sparse pages trigger keyless external search + rescue crawl
  and incremental indexing.
- **Unified background agents** — `crawler`, `discovery`, `result-sort`, `sorter` and
  `finder-helper` share one registry (`/api/v1/agents`); every agent defaults **off**
  and can be enabled by CLI flag, `.env` or live from the admin panel.
- **Live feedback** — Like/Dislike on results, CSV logs, dislike-triggered external
  top-30 search/crawl/index and re-sorting.
- **Safe Search** — deterministic multilingual classifier + AI sorter tag adult,
  violent and immoral pages as `unsafe` **in the database** (`docs.unsafe` in SQLite and
  `unsafe` in `docs.json`). Admin can **force Safe Search ON** for all users; otherwise
  each user chooses in Settings (ON by default). Safe mode filters search, suggestions,
  AI retrieval/fetch, AI sorting candidates and external search results.
- **SOUL charter** — `SOUL.md` defines the AI answer agent's behavior (own knowledge
  first, optional search tool, cite sources, honest fallback).

### Operations
- **Admin panel** at `/admin/crawl` (unlisted, password protected; default password
  `26mio`, override with `BEGARD_ADMIN_PASSWORD`) — live crawl status, frontier
  explorer, Safe Search lock, tri-state optional AI flag overrides, discovery,
  agents, domains, audit log, exports, purge.
- **`begard-tui`** — ratatui crawl-management console (dashboard, queue, controls,
  domains, audit, corpus search).
- **`crawl-admin`/`admin` CLI** — queue/control/tick/discovery/cache/audit operations.
- **Feature catalog** — 800 documented features served at `/api/v1/features` (see
  [`FEATURES.md`](FEATURES.md)).

---

## Quick start

### Prerequisites
- **Rust** stable (edition 2021) + Cargo — <https://rustup.rs>
- **Node.js 20+** with npm (to build the SPA)
- **OpenSSL dev headers + pkg-config** (the crawler uses `native-tls`):
  - Debian/Ubuntu: `sudo apt-get install -y build-essential pkg-config libssl-dev`
  - Fedora: `sudo dnf install -y gcc pkgconf-pkg-config openssl-devel`
  - macOS: `xcode-select --install` (OpenSSL via Homebrew if needed)

### Build & run

```bash
git clone https://github.com/iamnotmamad/begard-search-engine.git
cd begard-search-engine

# 1. Build the SPA and the release binaries (begard, begard-tui, begard-bench)
scripts/build.sh

# 2. Start the server on http://127.0.0.1:5000
scripts/run.sh
```

`scripts/run.sh` seeds the offline demo corpus automatically if `data/docs.json`
does not exist yet, then starts Begard with the common local flags
(`--sorter-agent --search-agent --finder-helper-agent --ai-sort --result-agent`).
Extra arguments are forwarded to `begard serve`, so you can override agent switches:

```bash
scripts/run.sh --no-search-agent --no-sorter-agent   # everything optional off
PORT=8080 scripts/run.sh                             # different port
BEGARD_DATA=/tmp/begard-data scripts/run.sh          # different data directory
```

To start with **no agents** by default, run the binary directly:

```bash
./target/release/begard serve --addr 127.0.0.1:5000 --data data
```

> All background/optional agents are **off by default**. Flags such as
> `--search-agent`, `--sorter-agent`, `--finder-helper-agent`, `--result-agent`,
> `--ai-sort` and `--web-fetch` enable them; `--no-*` always wins. They can also be
> toggled live from the admin panel without restarting.

### Manual build (without the helper script)

```bash
# SPA
cd web
npm ci
npm run build          # outputs dist/index.html, app.js, app.css

# Rust
cd ..
cargo build --release --manifest-path Cargo.toml
./target/release/begard seed-demo --data data
./target/release/begard serve --addr 127.0.0.1:5000 --data data
```

Open <http://127.0.0.1:5000>. If `web/dist` is missing the server answers `503`
with a build hint.

### Development mode

```bash
scripts/dev.sh
```

Starts Vite on <http://127.0.0.1:5173> (hot reload, proxying `/api`, `/health`,
`/favicon`, `/fonts`, `/opensearch.xml` to the backend) and the debug Rust server on
`http://127.0.0.1:5000`.

---

## Configuration

Copy [`.env.example`](.env.example) to `.env` at the repo root and edit.
Real environment variables always win over `.env` values. Nothing is required to run
the demo — the LLM endpoint is optional and every AI feature degrades to a
deterministic fallback when the model is unavailable.

| Area | Key variables | Notes |
|------|---------------|-------|
| LLM endpoint | `SORTER_AGENT_BASE_URL`, `SORTER_AGENT_MODEL`, `SORTER_AGENT_API_KEY` (or `AI_AGENT_*`) | OpenAI-compatible endpoint; used by sorter/search/sort/finder agents |
| Agents | `*_ENABLED`, `*_INTERVAL_SECS`, `AI_AGENT_SORT_ENABLED`, `AI_AGENT_WEB_FETCH`, `AI_AGENT_RESCUE_*` | All off by default; CLI flags / admin overrides |
| Crawler | `CRAWLER_WORKERS` (default 500), `CRAWLER_NEW_SITE_WORKERS`, `CRAWLER_MAIN_SECTION_WORKERS`, `CRAWLER_MISC_PAGE_WORKERS`, `CRAWLER_TIMEOUT` | Adaptive AIMD window keeps sockets healthy |
| Discovery | `DISCOVERY_INTERVAL_SECS`, `DISCOVERY_DAILY_LIMIT`, `DISCOVERY_RESULTS=30`, `DISCOVERY_BACKEND=auto` | Keyless `ddgs`; no API keys, no Google |
| Result agent | `RESULT_AGENT_ENABLED`, `RESULT_AGENT_INTERVAL_SECS`, `RESULT_AGENT_MAX_QUERIES`, `RESULT_AGENT_WEAK_HITS` | Periodic weak-query rescue |
| Admin | `BEGARD_ADMIN_PASSWORD` (default `26mio`) | Protects `/admin*`, `/api/v1/admin/*` and mutating crawl/reload/agent endpoints |
| HTTP security | `BEGARD_COOKIE_SECURE` (auto behind HTTPS), `BEGARD_CRAWLER_ALLOW_INVALID_CERTS` (default `0`) | Secure cookies, CSP/security headers, SSRF-safe DNS/redirects, TLS verification on by default |
| Data | `--data DIR` (default `data`) | `docs.json`, `begard.db`, `topics.json`, `live_feedback.csv`, runtime lexicon |

See [`.env.example`](.env.example) for the full annotated list.

Generated data (gitignored): `docs.json` + `begard.db` (SQLite with `docs`,
`vocabulary`, `term_edges`, `crawl_queue`, `http_cache`, `crawl_seen`, `users`,
`sessions`, `threads`, `ai_cache`, `crawl_audit`, …), `topics.json`,
`live_feedback.csv`, runtime `lexicon.json`.

---

## Safe Search

- **Default:** on for users, with a toggle in **Settings → Search & AI**.
- **Admin force:** enable «جست‌وجوی ایمن اجباری» in `/admin/crawl` (Overview card or
  Controls tab) or via CLI:
  `begard crawl-admin control --safe-search-forced on --data data`.
  When forced, the user toggle is disabled/locked and user parameters are ignored.
- **Database tagging:** unsafe pages are tagged with `"unsafe": true` in `docs.json`
  and `unsafe = 1` in SQLite `docs`. Tags come from the deterministic classifier on
  index/add and from the AI sorter (`unsafe_indices`) when it runs. The admin status
  API reports `unsafe_docs`.
- **AI awareness:** AI sorting excludes unsafe candidates, AI Overview/AI Mode filter
  retrieval and fetched pages, keyless external discovery drops unsafe results in safe
  mode, and AI answer caches are keyed by safe/open mode.

AI feature flags can be overridden live from the admin **Controls** tab (or CLI):
`--search-agent`, `--ai-sort`, `--web-fetch`, `--rescue`, `--sorter-agent`,
`--finder-helper-agent`, `--result-agent` accept `on | off | default` where `default`
resets to the server startup flag.

---

## Admin panel & crawl management

The admin panel is **unlisted** — there are no public links to it.

- URL: <http://127.0.0.1:5000/admin/crawl>
- Auth: HTTP Basic prompt (any username + admin password), or `X-Admin-Token` header /
  `?token=` for API calls. Default password: `26mio` — **change it** with
  `BEGARD_ADMIN_PASSWORD` before exposing the server.
- Features: status cards, pause/auto/tick, discovery card, Safe Search lock + optional
  AI flag overrides, frontier filters/bulk actions/add URLs, domains, audit/suggestions,
  cache clearing and exports.

### Binaries

| Binary | Purpose |
|--------|---------|
| `begard` | CLI + `serve` web server (Axum). Main entry point. |
| `begard-tui` | Ratatui crawl-management console (dashboard, queue, controls, domains, audit, search). |
| `begard-bench` | Search benchmark ladder generator/evaluator. |

### `begard` command reference

```bash
B=./target/release/begard

# Server (all agents/flags optional; defaults are OFF unless set in .env)
$B serve --addr 127.0.0.1:5000 --data data \
    [--sorter-agent|--no-sorter-agent] \
    [--search-agent|--no-search-agent]   # --ai-agent alias
    [--web-fetch|--no-web-fetch] \
    [--ai-sort|--no-ai-sort] \
    [--finder-helper-agent|--no-finder-helper-agent] \
    [--result-agent|--no-result-agent] \
    [--auto-crawl-interval SECS] [--auto-crawl-batch N] [--no-auto-crawl] [--no-auto-lexicon]

# Data & indexing
$B seed-demo --data data                         # offline fa/ar/en demo corpus
$B crawl https://example.ir --data data          # fetch + index one URL (upsert)
$B crawl-site https://www.digiato.com --max-pages 40 --depth 2 --mode 1-4 --discover
$B index-site https://www.digiato.com --max-pages 60 --depth 4 --max-per-section 8
$B crawl-seeds --file seeds/sites.txt --max-sites 5 --max-pages 5 --depth 1
$B discover --max-new-sites 10 --max-pages 3
$B frontier --limit 20 --status pending --retry-failed --data data
$B purge-domain digiato.com --data data
$B reload --data data                            # hot reload docs.json (via API too)

# Query & lexicon
$B search "هوش مصنوعی" --data data --limit 10
$B list --limit 20 --data data
$B stats --data data
$B lexicon [--term WORD] [--grow] --data data
$B topics [--domain DOMAIN] --data data
$B sorter [--words a,b] [--sites N] --data data
$B finder-helper [--run] --data data
$B result-agent --data data
$B clear-cache --data data                       # clear AI overview/sort/rescue cache

# Crawl management (direct SQLite or HTTP)
$B crawl-admin status --json --data data
$B crawl-admin queue [--status S] [--source S] [--domain D] [--q TEXT] [--sort ...] --limit 40
$B crawl-admin add https://example.ir --priority 2000 --source admin
$B crawl-admin pause | resume | tick --force
$B crawl-admin control \
    [--interval S] [--batch N] [--window N] [--max-pending N] [--max-discovery N] \
    [--auto on|off] [--recrawl on|off] [--follow on|off] [--discovery on|off] \
    [--safe-search-forced on|off] [--allow a,b] [--block a,b] \
    [--search-agent on|off|default] [--ai-sort on|off|default] \
    [--web-fetch on|off|default] [--rescue on|off|default] \
    [--sorter-agent on|off|default] [--finder-helper-agent on|off|default] \
    [--result-agent on|off|default] [--json]
$B crawl-admin discovery [--run] [--server URL] [--token T] [--json]
$B crawl-admin result-agent [--run] [--server URL] [--token T] [--json]
$B crawl-admin clear-cache [--json]
$B crawl-admin audit | export --format csv|json
$B crawl-admin delete-domain DOMAIN | requeue-domain DOMAIN | purge-domain DOMAIN
```

`on|off|default` tri-state flags set the live chat/admin override; `default` clears the
override so the startup flag/`.env` value applies. `crawl-admin control` writes to
SQLite `crawl_meta` directly, so a running server picks changes up within ~1 second.

TUI: `./target/release/begard-tui --data data [--server http://127.0.0.1:5000]`
— tabs: Dashboard, Queue, Controls (including Safe Search lock and optional AI flag
toggles), Domains, Audit/Suggestions, Search. Keys: arrows/`j`/`k`, space/Enter to
toggle/edit, `s` save controls, `r` reload.

---

## Project structure

```
.
├── Cargo.toml / Cargo.lock
├── README.md
├── LICENSE
├── CONTRIBUTING.md · SECURITY.md · CODE_OF_CONDUCT.md
├── AGENTS.md                  # notes for coding agents working in this repo
├── SOUL.md                    # AI answer-agent charter (embedded in the binary)
├── FEATURES.md                # 800-feature catalog
├── .env.example               # annotated configuration
├── docs/screenshots/          # v1/v2 UI screenshots used in this README
├── src/                       # Rust core (server, index, crawler, store, AI, ...)
│   └── bin/                   # begard-tui, begard-bench
├── web/                       # React 19 + TypeScript + Vite SPA
├── seeds/                     # Persian seed domains + lexicon seed
├── bench/                     # search benchmark ladder reports
├── scripts/
│   ├── build.sh               # npm SPA build + cargo release build
│   ├── run.sh                 # run the release server
│   └── dev.sh                 # Vite dev server + backend
└── .github/
    ├── workflows/ci.yml       # Rust tests/build + SPA typecheck/build
    ├── dependabot.yml
    ├── ISSUE_TEMPLATE/
    └── pull_request_template.md
```

### Source layout (`src/`)

| Module | Responsibility |
|--------|----------------|
| `main.rs` | CLI argument parsing, `serve` wiring, `crawl-admin`, commands |
| `lib.rs` | Module exports |
| `server.rs` | Axum router/handlers, SPA serving, search pipeline call, AI streaming/threads/notebooks/auth, live feedback, admin APIs, background agent loops |
| `index.rs` | In-memory index: BM25F, semantic synonyms/char n-grams, learned edges, ranking boosts, MMR diversity, sitelinks, query operators, sections, Safe Search (`search_safe`, `Doc.unsafe_flag`, classifier tagging in `add_docs`, `docs_mut`) |
| `tokenizer.rs` | Persian/Arabic normalization, ZWNJ, digits, light stemming |
| `learn.rs` | Vocabulary df/cf and cross-domain association graph learning |
| `rank_features.rs` | MWMBl-inspired field position/length/coverage rank features |
| `mmr.rs` | Maximal marginal relevance diversity reranking |
| `query_intel.rs` | Intent, language, topic inference, transliteration, facets |
| `crawler.rs` | HTTP fetching (native-tls, buffered/streamed), extraction, sitemaps/robots/feeds, link discovery, crawl configs and modes |
| `crawl_policy.rs` | Pure crawl policy: robots parsing/precedence, URL scoring, traps/assets/utility filters, feeds/sitemaps parsing, near-dup hashes/SimHash/Jaccard |
| `wave.rs` | Wave site scheduler helpers and Adaptive AIMD window |
| `store.rs` | SQLite WAL store: `docs` (incl. `unsafe`), `vocabulary`, `term_edges`, `crawl_queue`, `http_cache`, `crawl_seen`, `search_log`, `users`, `sessions`, `threads`, `chat_messages`, `notebooks`, `ai_cache`, `crawl_audit`, `crawl_suggestions`, `crawl_control_v1` meta, etc. |
| `crawl_admin.rs` | `CrawlControl` / `CrawlControlPatch` (safe_search_forced, tri-state AI flag overrides, discovery, domains), domain policy, URL parsing, admin helpers |
| `agents.rs` | Unified background-agent specs/status registry (`/api/v1/agents`) |
| `config.rs` | `.env` loader, sorter/AI/finder/result/crawler/discovery configs |
| `lexicon.rs`, `translate.rs`, `topics.rs`, `sorter.rs`, `finder_helper.rs` | Lexicon load/merge/grow, keyless translation providers, domain topic profiles, LLM sorter agent, model discovery/benchmarking |
| `ai_agent.rs` | LLM client (SSE + JSON fallback, rate-limit retries), `search_begard`/`web_fetch` tool loop, grounded extractive fallback, SOUL charter embedding |
| `ai_pipeline.rs` | Query understanding, plan/sub-queries, multi-round retrieval, passage rerank, sufficiency gate, source selection (Safe Search aware) |
| `ai_sort.rs` | AI result sorting + strict deterministic Google-level quality gate, safe prompt/`unsafe_indices` parsing, heuristic fallbacks |
| `safe_search.rs` | Deterministic multilingual adult/violence/immorality classifier, classification helpers, backfill |
| `web_discovery.rs` | Keyless `ddgs` web-search discovery (no Google/API keys), query planner, filtering, quota/throttle, Safe Search-aware parsing |
| `search_rescue.rs` | External search rescue picking/merging helpers |
| `live_feedback.rs` | Like/dislike CSV log, sanitization, ISO-8601 timestamps |
| `fetch.rs` | SSRF-guarded page fetching/extraction for AI `web_fetch` and live full-page retrieval |
| `accounts.rs` | Pure-Rust password hashing, tokens, validation, guest identity helpers |
| `features.rs` | Machine-readable feature catalog (800 entries) |

Frontend (`web/src/`): `App.tsx`/`router.ts` pages (`pages/Home.tsx`,
`pages/Results.tsx`, `pages/Ai.tsx`, `pages/Auth.tsx`, `pages/AdminCrawl.tsx`,
`pages/SuggestSite.tsx`, `pages/Info.tsx`), `settings.tsx` (theme, language, density,
accent, Safe Search, AI prefs), `ai.tsx` (`AiStatusProvider` exposing effective
`safeSearchForced` + agent flags), `auth.tsx`, `components.tsx`, `markdown.ts`,
`icons.tsx`, `styles.css`. Build output lives in `web/dist/` (gitignored).

---

## HTTP API overview

### Public
- `GET /`, `/search`, `/ai`, `/login`, `/signup`, `/account`, `/about`, `/suggest-site` → SPA shell
- `GET /api/v1/search?q=&page=&limit=&section=all|news|sites&sort=relevance|newest&ai_sort=1&safe_search=0|1`
- `GET /api/v1/search-config`, `GET /api/v1/ai/status`, `GET /api/v1/search-agent` (alias)
- `GET /api/v1/suggest?q=`, `GET /api/v1/suggest-os?q=`, `GET /api/v1/transliterate?q=`
- `GET /api/v1/trending`, `GET /api/v1/home` (unsafe docs filtered), `GET /api/v1/stats`, `GET /api/v1/crawler`, `GET /api/v1/features`
- `GET /api/v1/history`, `DELETE /api/v1/history[?q=]`
- `POST /api/v1/ai/overview`, `GET /api/v1/ai/stream` (SSE: `status|sources|delta|done|error`)
- `GET/POST /api/v1/ai/threads`, `GET/DELETE/POST /api/v1/ai/threads/{id}`, `POST /api/v1/ai/feedback`, notebooks endpoints
- `POST/GET /api/v1/live-feedback` (JSON `safe_search` supported)
- `POST /api/v1/ai-sort`
- Auth: `POST /api/v1/auth/signup|login|logout|profile`, `GET /api/v1/auth/me`
- `GET/POST /api/v1/suggest-site` (requires a signed-in account)
- `GET /api/v1/site`, `GET /api/v1/frontier`
- Query tools: `/api/v1/learned`, `/api/v1/lexicon`, `/api/v1/topics`, `/api/v1/query-intel`, `/api/v1/link-score`, `/api/v1/robots`
- `GET /health`, `/robots.txt`, `/sitemap.xml`, `/opensearch.xml`, `/favicon.svg`, `/favicon/{domain}`, `/fonts/Vazir.woff`
- `GET /api/v1/agents`, `/api/v1/sorter`, `/api/v1/finder-helper`, `/api/v1/notebooks`

All responses carry browser hardening headers (CSP, `X-Content-Type-Options`,
`X-Frame-Options`, `Referrer-Policy`, `Permissions-Policy`, COOP/CORP; HSTS over HTTPS).
Session/guest cookies are `HttpOnly` + `SameSite=Lax` and `Secure` over HTTPS.

### Admin (password protected)
`/admin`, `/admin/crawl` (unlisted SPA pages), `/api/v1/admin/*`, and mutating
crawl/agent endpoints (`POST /api/v1/crawl`, `/api/v1/index-site`, `/api/v1/reload`,
`/api/v1/auto-crawl`, `/api/v1/frontier/retry`, `/api/v1/sorter/run`,
`/api/v1/finder-helper/run`, `/api/v1/lexicon/grow`). Auth via HTTP Basic
(any username + admin password), `X-Admin-Token` header, or `?token=` query parameter.
Default password `26mio`; override with `BEGARD_ADMIN_PASSWORD` (legacy
`BEGARD_ADMIN_TOKEN` also works). Comparisons are constant-time and empty expected
passwords fail closed.

- `GET /api/v1/admin/crawl/status` — counts, control, effective flags, discovery, agents,
  crawler telemetry, RSS, docs, `unsafe_docs`, http cache, `ai_cache_rows`
- `GET /api/v1/admin/crawl/queue` — filtered/paginated frontier
- `POST /api/v1/admin/crawl/queue/add|queue/action`
- `POST /api/v1/admin/crawl/control` — partial `CrawlControlPatch`; optional flag fields
  accept `true`/`false` (force) or `null` (reset to startup default); omitted = keep
- `POST /api/v1/admin/crawl/discovery/run` — manual keyless discovery run
- `POST /api/v1/admin/agents/result-sort/run` — force result-quality agent tick
- `POST /api/v1/admin/crawl/cache/clear` — clear AI overview/sort/rescue cache
- `GET /api/v1/admin/crawl/export?format=csv|json`, `GET /api/v1/admin/crawl/audit`
- `POST /api/v1/admin/crawl/tick`, `POST /api/v1/admin/crawl/purge-domain`
- `POST /api/v1/crawl`, `/api/v1/index-site`, `/api/v1/frontier/retry`, `/api/v1/reload`,
  `/api/v1/auto-crawl`, `/api/v1/sorter/run`, `/api/v1/finder-helper/run`,
  `/api/v1/lexicon/grow` (same admin password gate)

---

## Search pipeline

1. Query normalization + operator parsing + query intelligence (intent, language,
   topic, transliteration).
2. Lexicon/synonym concept expansion, learned-edge soft expansions, joined-compound
   split heuristics, spell correction fallback.
3. FTS/postings candidate retrieval, BM25F scoring, semantic char n-gram cosine,
   proximity/adjacent bigram/title coverage boosts, MWMBl rank features, authority
   tie-breaker.
4. Quality/freshness priors, near-duplicate title suppression, MMR diversity and
   per-domain caps, sitelinks promotion for navigational queries.
5. Safe Search filtering (`search_safe` skips `doc.unsafe_flag` when effective safe is
   on; admin forced lock overrides user parameter).
6. Optional AI sorting (`ai_sort=1`): top 50 candidates → LLM/heuristic strict quality
   assessment (safe prompt requests `unsafe_indices`) → unsafe candidates tagged in
   Index/docs.json/SQLite and excluded in safe mode → if irrelevant/sparse, keyless
   external search (20–30 results) + rescue crawl/index up to 24 pages → re-run local
   search/sort once. Results carry `ai_sorted`, `unsafe_order`, etc.

---

## Frontend

```bash
cd web
npm ci
npm run dev      # Vite dev server (proxy config in vite.config.ts)
npm run build    # tsc --noEmit && vite build → dist/
```

- React 19 + TypeScript + Vite, no UI framework; CSS variables and glass-style layout in
  `styles.css`.
- Persian-first RTL, English available via Settings → Language; dark/light/system theme,
  density, accent, font size, animations.
- Search history/suggestions, sections (All/AI/News/Sites), Safe Search toggle, AI
  Overview/AI Mode streaming, admin crawl console, auth pages, suggest-site page.
- The SPA is served by the Rust server from `web/dist`; in production run
  `scripts/build.sh` before `scripts/run.sh`.

---

## Runtime data (`--data DIR`, default `data`)

- `docs.json` — corpus mirror (hot-reloaded by `serve` when written atomically; fields
  include `unsafe`).
- `begard.db` — SQLite (WAL, `synchronous=NORMAL`): docs mirror incl. `unsafe`, learned
  vocabulary/edges, crawl frontier, HTTP cache, crawl seen ledger, search log, accounts,
  chat threads/messages/feedback, notebooks, AI cache, finder-helper tables, crawl audit
  and suggestions, `crawl_meta` (`crawl_control_v1`, discovery quota/status, lexicon).
- `topics.json` — per-domain topic profiles (agent summaries preserved).
- `live_feedback.csv` — append-only user feedback log (queries, votes, result snapshots,
  rescue/agent metadata).
- `lexicon.json` — runtime grown lexicon (seed in `seeds/lexicon.json`).

---

## Testing & benchmarks

```bash
scripts/build.sh                                              # SPA + release binaries

# Rust unit tests (225 tests: tokenizer, ranking, operators, crawler/policy,
# Safe Search, AI sort, store, admin controls, config, features, ...)
cargo test --manifest-path Cargo.toml
cargo check --all-targets --manifest-path Cargo.toml

# Frontend typecheck + production build
cd web && npm run build

# Search benchmark ladder (uses the live corpus in data/)
./target/release/begard-bench --data data --levels 50 --per-level 50 \
  --out bench/ladder_report.json --failures bench/ladder_failures.txt
```

The benchmark ladder results are recorded in [`bench/LADDER.md`](bench/LADDER.md)
(`bench/ladder_report.json`, failures in `bench/ladder_failures.txt`). Unit tests cover
tokenizer, ranking/operators, query intel, crawler policy, Safe Search classifier and
index filtering, AI sort (including unsafe parsing/exclusion), store persistence
(including `docs.unsafe` roundtrip), admin tri-state control patches, discovery parsing,
live feedback CSV, agents/config defaults, and the feature catalog (800 entries).

CI runs both jobs on every push and pull request (`.github/workflows/ci.yml`).

---

## خلاصهٔ فارسی

**بگرد** یک موتور جست‌وجوی فارسی‌محور و چندزبانه است که کاملاً روی سرور خودتان اجرا
می‌شود: هستهٔ خزش و ایندکس به زبان **Rust**، ذخیره‌سازی **SQLite** و رابط کاربری
**React/TypeScript** راست‌به‌چپ.

- خزندهٔ موجی هم‌زمان (تا ۵۰۰ سایت)، رعایت `robots.txt`، نقشهٔ سایت و فیدها،
  کشف نشانی‌های تازه با جست‌وجوی وب **بدون کلید API** (کتابخانهٔ `ddgs`؛ بدون Google).
- جست‌وجوی BM25F با پشتیبانی فارسی (نیم‌فاصله، اعداد، حروف عربی)، مترادف‌ها،
  یادگیری خودکار واژگان و ارتباط‌ها، عملگرهای `site:`، `"عبارت دقیق"`، `intitle:`،
  `filetype:`، `lang:`، `before:`/`after:` و بخش‌های «همه / اخبار / سایت‌ها / هوش مصنوعی».
- **هوش مصنوعی اختیاری**: خلاصهٔ هوش مصنوعی و حالت گفتگو (AI Mode) با جریان زنده،
  مرتب‌سازی نتایج با هوش مصنوعی، دروازهٔ کیفیت سخت‌گیرانه و جست‌وجوی بیرونی/خزش کمکی
  وقتی نتیجه کم یا ضعیف است. همهٔ عامل‌ها به‌صورت پیش‌فرض خاموش‌اند و در صورت خاموش
  بودن با روش قطعی و بدون مدل کار می‌کنند.
- **جست‌وجوی ایمن (Safe Search)**: محتوای مستهجن، خشونت‌آمیز و غیراخلاقی در پایگاه
  داده با برچسب `unsafe` ذخیره و از نتیجه‌ها حذف می‌شود. مدیر می‌تواند آن را برای همه
  اجباری و قفل کند؛ در غیر این صورت هر کاربر در تنظیمات آن را روشن/خاموش می‌کند
  (پیش‌فرض: روشن).
- **پنل مدیریت خصوصی** در `/admin/crawl` (رمز پیش‌فرض `26mio` — با
  `BEGARD_ADMIN_PASSWORD` عوض کنید): وضعیت خزنده، صف، کنترل‌های زنده، قفل جست‌وجوی
  ایمن، پرچم‌های اختیاری هوش مصنوعی، دامنه‌ها، رویدادها و خروجی‌ها.

**ساخت و اجرا:**

```bash
scripts/build.sh
scripts/run.sh
```

سپس مرورگر را روی <http://127.0.0.1:5000> باز کنید. برای تغییر تنظیمات، فایل
[`.env.example`](.env.example) را به `.env` کپی کنید.

---

## Developers

- **persia Lab** ([iamnotmamad](https://github.com/iamnotmamad)) — creator & maintainer
- **OpenCode** — AI coding agent used for development
- **DeepSeek** — AI model powering development and the AI agents

## Contributing & security

Contributions are welcome — see [`CONTRIBUTING.md`](CONTRIBUTING.md). Please report
security issues privately as described in [`SECURITY.md`](SECURITY.md), and follow the
[`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md).

## License

[MIT](LICENSE) © Begard contributors. Built with ❤️ for the Persian web.


---

## 🔗 Persia Bot — Find us everywhere · پرشیا بات رو همه‌جا پیدا کنین

- **GitHub:** [@iamnotmamad](https://github.com/iamnotmamad)
- **Telegram channel · کانال تلگرام:** [@persiabot_org](https://t.me/persiabot_org)
- **Instagram · اینستاگرام:** [@persia.bot.official](https://www.instagram.com/persia.bot.official/)
- **Twitter/X · توییتر:** [@persiabot](https://x.com/persiabot)
- **YouTube · یوتیوب:** [@persiabot](https://youtube.com/@persiabot)
- **Hugging Face:** [@mamadmm](https://huggingface.co/mamadmm)
- **Simorgh on Cafe Bazaar · سیمرغ در کافه‌بازار:** [org.persia.simorgh.lab](https://cafebazaar.ir/app/org.persia.simorgh.lab)
- **Simorgh on Myket · سیمرغ در مایکت:** [org.persia.simorgh.lab](https://myket.ir/app/org.persia.simorgh.lab)
