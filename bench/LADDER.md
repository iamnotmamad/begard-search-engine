# Begard v2 — 50-Level Search Benchmark Ladder

A repeatable benchmark that builds **50 levels × 50 distinct search titles = 2500 queries** from the live corpus (brand/domain labels, title prefixes/middles, heading phrases, meta phrases) and checks whether the source site is ranked in the top 3 for brand/navigational queries or top 5 for content queries.

**Final result:** 2485/2500 pass (99.4%) · brand 803/804 · content 1682/1696 · MRR 0.976 · avg rank 1.09 · docs 2047 · domains 902

## Iterations

| Step | Change | Pass | Brand | Content | MRR |
|---|---|---:|---:|---:|---:|
| Baseline | BM25F + semantic + learned edges | 2054/2500 (82.2%) | 372/779 | 1682/1721 | 0.777 |
| 1 | Host-label navigational index (domain tokens match site name; suffix tokens down-weighted; leftmost label boosted) | 2460/2500 (98.4%) | 778/779 | 1682/1721 | 0.944 |
| 2 | Stronger title-coverage + exact title-phrase bonus | 2465/2500 (98.6%) | 779/779 | 1686/1721 | 0.952 |
| 3 | Tuned exact title-phrase / exact-title premium | 2467/2500 (98.7%) | 779/779 | 1688/1721 | 0.956 |
| 4 | Word-network v3 rebuild (windowed co-occurrence, registrable-domain dedup, ZWNJ canonical tokens, multilingual noise filter) | 2476/2500 (99.0%) | 809/809 | 1667/1691 | 0.958 |
| 5 | Crawl-intelligence pass (operator filters, refreshed corpus 1070 docs) | 2477/2500 (99.1%) | 818/818 | 1659/1682 | 0.959 |
| 6 | AI Overview/AI Mode/accounts pass (no ranking changes; refreshed corpus 1142 docs) | 2477/2500 (99.1%) | 837/837 | 1640/1663 | 0.960 |
| 7 | React UI + phrase/compound/search polish (corpus 1175 docs) | 2482/2500 (99.3%) | 840/840 | 1642/1660 | 0.967 |
| 8 | Soft-AND coverage relaxation, RM3 feedback, SDM bigram saturation, title phrase bonus, `آموزش` optional intent, `is_low_value` precompute + dedupe cache (corpus 2047 docs vs 1175: fewer brand queries generated, more content queries) | 2485/2500 (99.4%) | 803/804 | 1682/1696 | 0.976 |

Commands:

```bash
cargo build --release --manifest-path Cargo.toml
./target/release/begard-bench --data data --levels 50 --per-level 50 \
  --out bench/ladder_report.json --failures bench/ladder_failures.txt
```

## Per-level results

| Level | Pass | Brand | Content | MRR |
|---:|---:|---:|---:|---:|
| 1 | 50/50 | 21/21 | 29/29 | 0.95 |
| 2 | 50/50 | 26/26 | 24/24 | 0.99 |
| 3 | 49/50 | 21/22 | 28/28 | 0.95 |
| 4 | 50/50 | 20/20 | 30/30 | 0.97 |
| 5 | 49/50 | 21/21 | 28/29 | 0.95 |
| 6 | 50/50 | 20/20 | 30/30 | 0.99 |
| 7 | 50/50 | 19/19 | 31/31 | 0.98 |
| 8 | 50/50 | 22/22 | 28/28 | 0.99 |
| 9 | 50/50 | 19/19 | 31/31 | 0.98 |
| 10 | 50/50 | 22/22 | 28/28 | 0.99 |
| 11 | 50/50 | 19/19 | 31/31 | 1.00 |
| 12 | 49/50 | 22/22 | 27/28 | 0.98 |
| 13 | 50/50 | 16/16 | 34/34 | 0.99 |
| 14 | 50/50 | 23/23 | 27/27 | 0.98 |
| 15 | 50/50 | 10/10 | 40/40 | 0.99 |
| 16 | 50/50 | 20/20 | 30/30 | 0.99 |
| 17 | 50/50 | 17/17 | 33/33 | 1.00 |
| 18 | 50/50 | 25/25 | 25/25 | 0.96 |
| 19 | 50/50 | 20/20 | 30/30 | 0.99 |
| 20 | 50/50 | 20/20 | 30/30 | 0.99 |
| 21 | 50/50 | 16/16 | 34/34 | 0.98 |
| 22 | 50/50 | 19/19 | 31/31 | 1.00 |
| 23 | 49/50 | 26/26 | 23/24 | 0.97 |
| 24 | 50/50 | 20/20 | 30/30 | 0.98 |
| 25 | 50/50 | 19/19 | 31/31 | 0.99 |
| 26 | 50/50 | 20/20 | 30/30 | 1.00 |
| 27 | 50/50 | 18/18 | 32/32 | 1.00 |
| 28 | 50/50 | 23/23 | 27/27 | 0.99 |
| 29 | 49/50 | 20/20 | 29/30 | 0.96 |
| 30 | 50/50 | 24/24 | 26/26 | 0.98 |
| 31 | 50/50 | 18/18 | 32/32 | 0.99 |
| 32 | 50/50 | 21/21 | 29/29 | 0.98 |
| 33 | 50/50 | 24/24 | 26/26 | 1.00 |
| 34 | 50/50 | 20/20 | 30/30 | 1.00 |
| 35 | 50/50 | 17/17 | 33/33 | 1.00 |
| 36 | 50/50 | 20/20 | 30/30 | 1.00 |
| 37 | 50/50 | 20/20 | 30/30 | 1.00 |
| 38 | 50/50 | 18/18 | 32/32 | 0.99 |
| 39 | 50/50 | 24/24 | 26/26 | 1.00 |
| 40 | 50/50 | 13/13 | 37/37 | 0.99 |
| 41 | 47/50 | 0/0 | 47/50 | 0.94 |
| 42 | 47/50 | 0/0 | 47/50 | 0.88 |
| 43 | 50/50 | 0/0 | 50/50 | 0.92 |
| 44 | 49/50 | 0/0 | 49/50 | 0.97 |
| 45 | 50/50 | 0/0 | 50/50 | 0.91 |
| 46 | 50/50 | 0/0 | 50/50 | 0.95 |
| 47 | 50/50 | 0/0 | 50/50 | 0.96 |
| 48 | 49/50 | 0/0 | 49/50 | 0.94 |
| 49 | 50/50 | 0/0 | 50/50 | 0.96 |
| 50 | 48/50 | 0/0 | 48/50 | 0.94 |

## Remaining failures

15 failures remain (out of 2500): one brand miss (`nahad` → `nahad.uast.ac.ir` ranked 4 because three sibling `nahad.*` subdomains outrank it) and 14 content misses on generic shared chrome/heading/template phrases (e.g. «اخبار مهم», «پیام تبریک», «الگو:…» template pages). Detailed per-query failures are in `bench/ladder_failures.txt`.
