# AGENTS.md

Begard is a Persian-first, multilingual search engine: a Rust core + Axum server in
`src/` at the repo root and a React 19 + TypeScript + Vite SPA in `web/`. The legacy
v1 Python/Flask app was removed during the GitHub cleanup; the repo is v2-only now.

Keep this file, `README.md` and the other docs in sync when changing structure, flags,
endpoints or tests.

## Layout

- `src/` — Rust modules: `server.rs` (routes, AI/search/admin wiring, background
  loops), `index.rs` (BM25F + semantic/learned ranking, operators, sections, Safe
  Search), `crawler.rs` + `crawl_policy.rs` (fetch/extract/robots/sitemaps/filters),
  `store.rs` (SQLite WAL store), `learn.rs`, `tokenizer.rs`, `rank_features.rs`,
  `mmr.rs`, `wave.rs`, `crawl_admin.rs`, `agents.rs`, `config.rs`, `lexicon.rs`,
  `translate.rs`, `topics.rs`, `sorter.rs`, `finder_helper.rs`, `ai_agent.rs`,
  `ai_pipeline.rs`, `ai_sort.rs`, `safe_search.rs`, `web_discovery.rs`,
  `search_rescue.rs`, `live_feedback.rs`, `fetch.rs`, `accounts.rs`, `query_intel.rs`,
  `features.rs`, `main.rs`, `lib.rs`.
- `src/bin/` — `begard-tui.rs` (ratatui crawl console), `begard-bench.rs`.
- `web/` — SPA (`src/`, `styles.css`, `vite.config.ts`); build output goes to
  `web/dist/` (gitignored, served by the Rust server).
- `seeds/` — Persian seed domain lists + seed `lexicon.json`.
- `.env.example` — annotated runtime configuration; copy to `.env`.
- `web/public/fonts/Vazir.woff` — Persian UI webfont served by the Rust server from
  `web/dist/fonts/Vazir.woff`.
- `SOUL.md` (repo root) — AI answer-agent charter, embedded at compile time with
  `include_str!("../SOUL.md")`. Do not delete without updating `ai_agent.rs`.
- `FEATURES.md` + `src/features.rs` — feature catalog (800 entries; tests assert
  exact total/area counts).
- `scripts/build.sh|run.sh|dev.sh` — build SPA + release binaries, run release server,
  Vite dev + backend.
- `.github/workflows/ci.yml` — Rust tests/build + SPA typecheck/build.
- `data/` and `.env` are live/gitignored — never commit or delete them.

## Build, test, run

```bash
# SPA typecheck + build
cd web && npm run build

# Rust
cargo test --lib --manifest-path Cargo.toml     # currently 221 tests
cargo check --all-targets --manifest-path Cargo.toml
cargo build --release --manifest-path Cargo.toml

# Run (default data dir data, address 127.0.0.1:5000)
./target/release/begard seed-demo --data /tmp/opencode/begard-demo
./target/release/begard serve --addr 127.0.0.1:5000 --data data \
  --sorter-agent --search-agent --finder-helper-agent --ai-sort --result-agent
# or: scripts/run.sh
```

Debug builds are ~10–20× slower for search/crawl; use release for real use and load
tests. For a safe smoke test use a throwaway data dir (`/tmp/opencode/...`), not the
live `data`, and avoid starting crawls unintentionally (`--no-auto-crawl` or a demo
corpus). All agents/flags are optional and **default OFF**; explicit `--no-*` wins.
LLM endpoint errors (e.g. 429) must degrade to deterministic fallbacks.

## Domain rules & conventions

- **No Google API / no paid search APIs.** External discovery/rescue uses the keyless
  `ddgs` crate only; `DISCOVERY_BACKEND=google|all` is rejected.
- **Safe Search**: ON by default; admin can lock it ON via `CrawlControl.safe_search_forced`
  (admin panel or `crawl-admin control --safe-search-forced on|off`). When locked, user
  params are ignored. Unsafe docs are tagged `unsafe` in `docs.json` and `docs.unsafe=1`
  in SQLite (deterministic classifier in `safe_search.rs` + AI sorter `unsafe_indices`);
  safe mode filters search, suggest, AI retrieval/fetch, AI sort candidates, external
  discovery results and `/api/v1/home`. Overview cache keys include safe/open
  (`ov:13:`); sort cache keys include mode (`sort:v4:`).
- **Optional AI flags**: `CrawlControl` has `Option<bool>` overrides for `search_agent`,
  `ai_sort`, `web_fetch`, `rescue`, `sorter_agent`, `finder_helper_agent`,
  `result_agent`; `null` in a patch resets to startup default (`double_option_bool`
  deserializer). Background loops always run and poll effective flags; disabled agents
  keep deterministic fallbacks. `crawler`, `discovery`, `result-sort`, `sorter`,
  `finder-helper` share `/api/v1/agents`; the chat/summary AI agent is separate.
- **Admin panel** (`/admin`, `/admin/crawl`, `/api/v1/admin/*`, plus mutating
  crawl/agent/reload paths such as `/api/v1/crawl`, `/api/v1/index-site`,
  `/api/v1/reload`, `/api/v1/auto-crawl`, `/api/v1/frontier/retry`,
  `/api/v1/sorter/run`, `/api/v1/finder-helper/run`, `/api/v1/lexicon/grow`) is
  unlisted (no public links). Default password `26mio`; override with
  `BEGARD_ADMIN_PASSWORD`; accepts HTTP Basic, `X-Admin-Token`, or `?token=`.
  Comparisons are constant-time and empty expected passwords fail closed. Never weaken
  auth or add public links.
- **SSRF / browser security**: outbound fetchers (crawler, AI `web_fetch`, favicons,
  robots/suggestions) must use `fetch::is_allowed_public_url` +
  `fetch::secure_client_builder()` (DNS-filtering resolver) and
  `fetch::safe_redirect_policy`. Global middleware adds security headers; cookies are
  HttpOnly/SameSite=Lax and Secure over HTTPS (`BEGARD_COOKIE_SECURE=1` forces it).
  Keep TLS verification on by default (`BEGARD_CRAWLER_ALLOW_INVALID_CERTS` is opt-in).
- **UI**: Persian-first/RTL; only explicit Settings "English · LTR" switches to LTR.
  Flat transparent hairline glass with backdrop blur, minimal SVG background shapes,
  non-sticky bars, `html { zoom: .93 }`. Use `t(fa, en)` for strings.
- **Ranking/AI behavior**: strict Google-level quality gate in `ai_sort.rs`; weak/zero/
  low-count results trigger keyless external search requesting 20–30 results and rescue
  crawl/index up to `AI_AGENT_RESCUE_MAX_PAGES` (default 24), then one local re-search.
  No rescue banner is shown in the UI.
- **SQLite**: `data/begard.db` WAL; schema changes need migration-safe
  `CREATE TABLE IF NOT EXISTS` / `ALTER TABLE` guards and roundtrip tests. Corpus mirror
  is `docs.json`; persist updates under `AppState.persist_lock` and keep `Index::add_docs`
  / incremental upsert paths consistent.
- **Feature catalog**: add new entries to `FEATURES.md` and `features.rs` and update
  exact-count assertions in its test.
- **Docs**: update `README.md`, `.env.example` and this file when behavior/flags
  change. Commit only when asked; do not commit live data or build artifacts.

## Verification checklist

- `cargo test --lib --manifest-path Cargo.toml` — all tests pass.
- `cargo check --all-targets --manifest-path Cargo.toml` — binaries/TUI compile.
- `cd web && npm run build` — TS typecheck + SPA bundle succeeds.
- For server changes: release build, clear AI cache if cache formats changed
  (`begard clear-cache --data data`), restart carefully, and smoke-test `/health`,
  search, admin auth/control endpoints and Safe Search behavior with a throwaway data
  dir or the live server.
