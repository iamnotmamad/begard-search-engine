# Security Policy

## Supported versions

Begard is an actively developed project; security fixes are applied to the latest
`main` branch.

## Reporting a vulnerability

Please **do not** open public issues for security vulnerabilities. Report them privately
through GitHub's **Security → Report a vulnerability** (private vulnerability reporting)
for this repository, or contact the maintainers directly. Include:

- a description of the issue and its impact,
- steps to reproduce (proof-of-concept if possible),
- affected version/commit and configuration (which agents/flags are enabled),
- any suggested mitigation.

We will acknowledge your report as soon as possible, investigate, and coordinate a fix
and disclosure with you.

## Security notes for self-hosting

- **Admin panel**: `/admin`, `/admin/crawl` and `/api/v1/admin/*` are protected by an
  admin password. The default password (`26mio`) is public knowledge — **set
  `BEGARD_ADMIN_PASSWORD`** to a strong secret before exposing the server, and restrict
  access to the admin routes at your reverse proxy if possible.
- **Local server**: `begard serve` binds to `127.0.0.1:5000` by default. If you put it
  behind a public reverse proxy/tunnel, add TLS, rate limiting and authentication for
  admin APIs.
- **Outbound fetching**: the AI `web_fetch` tool and crawler refuse local/private/link-
  local/loopback hosts (SSRF guard in `src/fetch.rs` / crawler filters) and enforce
  redirect, content-type and byte budgets. Do not disable these guards.
- **LLM endpoints**: keep API keys in `.env` or environment variables, never in
  committed files. Model responses are treated as untrusted JSON; the sorter/agent
  parsers validate and clamp returned orders and flags.
- **Safe Search**: Safe Search is on by default and filtering/tagging is enforced
  server-side. If you force it on in admin settings, user-supplied parameters cannot
  disable it.
- **Scraping & robots**: the crawler honors `robots.txt`, crawl delays, sitemaps and
  external site policies. Respect applicable laws and website terms when crawling.
- **Data**: live data (`data`), SQLite databases, `live_feedback.csv` (may contain
  user search queries) and `.env` are gitignored. Back them up and protect them as you
  would any user data.

## Dependency advisories

Dependabot is enabled for Cargo, npm and GitHub Actions. If you discover a vulnerable
dependency, please report it privately as above.
