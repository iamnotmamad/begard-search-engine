# Contributing to Begard

Thanks for your interest in improving Begard! This guide covers the practical steps to
build, test and send a good pull request.

## Getting started

1. Fork the repository and clone your fork.
2. Install prerequisites:
   - Rust stable ([rustup.rs](https://rustup.rs))
   - Node.js 20+ with npm
   - OpenSSL headers + `pkg-config` (Debian/Ubuntu: `sudo apt-get install -y build-essential pkg-config libssl-dev`)
3. Build everything:

   ```bash
   scripts/build.sh
   ```

4. Run the test suite and typecheck:

   ```bash
   cargo test --manifest-path Cargo.toml
   (cd web && npm run build)
   ```

5. For UI work, use development mode:

   ```bash
   scripts/dev.sh
   ```

   Vite runs on <http://127.0.0.1:5173> with API requests proxied to the Rust server
   on port 5000.

## Project conventions

- **Backend**: Rust 2021, top-level modules in `src/`. Keep pure logic (parsing,
  policy, classification, ranking helpers) in testable functions/modules with unit tests
  next to the code (`#[cfg(test)] mod tests`).
- **Frontend**: React 19 + TypeScript + Vite in `web/src/`. Run `npm run build` before
  submitting; it runs `tsc --noEmit` first. The UI is Persian-first/RTL with English
  support via the `t(fa, en)` helper.
- **No Google API / no paid search API**: external web discovery uses the keyless
  [`ddgs`](https://crates.io/crates/ddgs) crate only.
- **Agents are optional**: any AI/background feature must default to off and have a
  deterministic fallback when disabled or when the model endpoint is unavailable.
- **Safe Search**: unsafe content filtering is enforced both in the index/SQLite
  (`docs.unsafe` / `"unsafe": true`) and at the API/AI layer. Do not bypass the admin
  lock (`safe_search_forced`).
- **Secrets & live data**: never commit `data/`, `.env`, `.env`, build artifacts or
  runtime logs. See `.gitignore`.
- **Feature catalog**: user-visible features are documented in `FEATURES.md` and the
  machine-readable catalog in `src/features.rs` (keep the unit-test count assertions
  in sync).
- **Admin panel**: `/admin` and `/admin/crawl` are intentionally unlisted; do not add
  public links to them. Never weaken the default admin auth flow.

## Making changes

- Keep commits focused and describe the *why* in the commit message.
- Add or update tests for behavior changes.
- Update `README.md`, `README.md`, `.env.example` and `FEATURES.md` when you
  change flags, endpoints or features.
- If you modify API request/response shapes, update the matching TypeScript types in
  `web/src/types.ts`.

## Pull requests

Before opening a PR, please make sure:

- [ ] `cargo test --manifest-path Cargo.toml` passes.
- [ ] `cargo build --release --manifest-path Cargo.toml` succeeds (at least
      `cargo check --all-targets --manifest-path Cargo.toml`).
- [ ] `cd web && npm run build` succeeds when the SPA changed.
- [ ] No secrets, live data or build outputs are included.
- [ ] The PR description explains what changed, why, and how it was verified.

## Reporting bugs & requesting features

Use the GitHub issue templates. Include reproduction steps, environment details (OS,
Rust/Node versions, flags/agents enabled) and relevant logs with secrets removed.

## Community

By participating you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).
