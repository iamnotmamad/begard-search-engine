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

- **Admin panel**: `/admin`, `/admin/crawl`, `/api/v1/admin/*` and the mutating
  crawl/agent/reload endpoints (`/api/v1/crawl`, `/api/v1/index-site`, `/api/v1/reload`,
  `/api/v1/auto-crawl`, `/api/v1/frontier/retry`, `/api/v1/sorter/run`,
  `/api/v1/finder-helper/run`, `/api/v1/lexicon/grow`) are protected by an admin
  password. Comparisons are constant-time and an empty expected password fails closed.
  The default password (`26mio`) is public knowledge — **set `BEGARD_ADMIN_PASSWORD`**
  to a strong secret before exposing the server, and restrict access to the admin
  routes at your reverse proxy if possible.
- **Local server**: `begard serve` binds to `127.0.0.1:5000` by default. If you put it
  behind a public reverse proxy/tunnel, add TLS, rate limiting and authentication for
  admin APIs. Cookies are `HttpOnly` + `SameSite=Lax` and become `Secure` automatically
  behind HTTPS (`X-Forwarded-Proto`/`Forwarded`) or with `BEGARD_COOKIE_SECURE=1`.
- **HTTP hardening**: responses include CSP, `X-Content-Type-Options: nosniff`,
  `X-Frame-Options: DENY`, `Referrer-Policy`, `Permissions-Policy`, COOP/CORP and HSTS
  over HTTPS. Static asset serving rejects traversal components, favicon/submit/robots
  endpoints validate public URLs, and CSV exports neutralize formula prefixes.
- **Outbound fetching**: the AI `web_fetch` tool, favicon fetcher, crawler and discovery
  refuse local/private/link-local/loopback/reserved hosts (SSRF guard in
  `src/fetch.rs` / crawler filters). Hostnames are resolved through an SSRF-safe DNS
  resolver and every redirect hop is re-validated; embedded credentials and non-http(s)
  schemes are rejected. The `198.18.0.0/15` fake-IP DNS pool used by local VPN/proxy
  clients is allowed for outbound hostnames, while the local VPN gateway/DNS
  `198.18.0.0/30` stays blocked. Crawler TLS certificate verification is ON by default; only
  set `BEGARD_CRAWLER_ALLOW_INVALID_CERTS=1` deliberately. Do not disable these guards.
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
