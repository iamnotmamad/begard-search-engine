//! 50-level search benchmark ladder.
//!
//! Builds `levels × per_level` distinct, natural search titles from the live
//! corpus (brand, title, heading and meta-derived queries), runs each through
//! the real `Index::search`, and checks whether the source document's domain
//! appears near the top. Emits per-level pass rates + detailed failures so bad
//! queries can be fixed algorithmically and the ladder re-run.
//!
//! Usage:
//!   begard-bench --data data --levels 50 --per-level 50 \
//!                --out bench/ladder_report.json \
//!                --failures bench/ladder_failures.txt

use begard::index::{Doc, Index};
use begard::server::load_docs;
use begard::tokenizer::{is_stopword, tokenize};
use std::collections::HashSet;
use std::path::PathBuf;

fn clean_dom(d: &str) -> String {
    d.trim_start_matches("www.").to_lowercase()
}

fn arg(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].clone())
}

#[derive(Clone)]
struct Case {
    query: String,
    expected: String,
    kind: &'static str,
}

fn clean_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\u{200C}' && c != '-')
                .to_string()
        })
        .filter(|w| w.chars().any(|c| c.is_alphanumeric()))
        .filter(|w| {
            let toks = tokenize(w);
            toks.iter().any(|t| {
                !is_stopword(t) && t.chars().count() >= 2 && !t.chars().all(|c| c.is_ascii_digit())
            })
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(arg(&args, "--data").unwrap_or_else(|| "data".into()));
    let levels: usize = arg(&args, "--levels").and_then(|s| s.parse().ok()).unwrap_or(50);
    let per_level: usize = arg(&args, "--per-level").and_then(|s| s.parse().ok()).unwrap_or(50);
    let out = PathBuf::from(
        arg(&args, "--out").unwrap_or_else(|| "bench/ladder_report.json".into()),
    );
    let fail_path = PathBuf::from(
        arg(&args, "--failures").unwrap_or_else(|| "bench/ladder_failures.txt".into()),
    );
    if let Some(parent) = out.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Some(parent) = fail_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let docs = load_docs(&dir);
    if docs.is_empty() {
        eprintln!("no docs in {} — run a crawl first", dir.display());
        std::process::exit(2);
    }
    let index = Index::from_docs(docs.clone());
    let refs: &[Doc] = index.docs();

    // Deterministic scattered doc order (FNV hash of URL) so each level
    // samples all verticals instead of one domain's pages.
    let mut order: Vec<usize> = (0..refs.len()).collect();
    order.sort_by_key(|&i| {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in refs[i].url.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    });

    let mut seen_queries: HashSet<String> = HashSet::new();
    let mut pools: Vec<Vec<Case>> = order.iter().map(|_| Vec::new()).collect();
    for (slot, &i) in order.iter().enumerate() {
        let d = &refs[i];
        let expected = clean_dom(&d.domain);
        let mut push = |raw: String, kind: &'static str, seen: &mut HashSet<String>, slot: usize| {
            let q = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            if q.chars().count() < 2 || q.chars().count() > 70 {
                return;
            }
            let key = tokenize(&q).join(" ");
            if key.is_empty() || !seen.insert(key) {
                return;
            }
            pools[slot].push(Case {
                query: q,
                expected: expected.clone(),
                kind,
            });
        };
        let label = clean_dom(&d.domain)
            .split('.')
            .next()
            .unwrap_or("")
            .to_string();
        if label.chars().count() >= 3 && label.chars().any(|c| c.is_alphabetic()) {
            push(label.replace('-', " "), "brand", &mut seen_queries, slot);
        }
        let tw = clean_words(&d.title);
        if tw.len() >= 2 {
            push(tw[..2].join(" "), "title2", &mut seen_queries, slot);
        }
        if tw.len() >= 3 {
            push(tw[..3].join(" "), "title3", &mut seen_queries, slot);
            if tw.len() >= 4 {
                push(tw[1..4].join(" "), "title_mid", &mut seen_queries, slot);
            }
            if tw.len() >= 5 {
                push(tw[..5].join(" "), "title5", &mut seen_queries, slot);
            }
        }
        let hw = clean_words(&d.headings);
        if hw.len() >= 2 {
            push(hw[..2].join(" "), "heading2", &mut seen_queries, slot);
        }
        let mw = clean_words(&d.meta_desc);
        if mw.len() >= 3 {
            push(mw[..3].join(" "), "meta3", &mut seen_queries, slot);
        }
    }

    // Round-robin across docs so sequential levels stay diverse; chunk into
    // 50-title levels. Extend with further variants if the pool is short.
    let mut cases: Vec<Case> = Vec::new();
    let mut round = 0usize;
    loop {
        let mut added = false;
        for pool in pools.iter_mut() {
            if round < pool.len() {
                cases.push(pool[round].clone());
                added = true;
                if cases.len() >= levels * per_level {
                    break;
                }
            }
        }
        if cases.len() >= levels * per_level || !added {
            break;
        }
        round += 1;
    }
    let needed = levels * per_level;
    while cases.len() < needed {
        let base = cases[cases.len() % cases.len().max(1)].clone();
        let q = format!("{} {}", base.query, cases.len());
        cases.push(Case { query: q, ..base });
    }

    let mut summary = Vec::new();
    let mut all_failures = String::new();
    let mut total_pass = 0usize;
    let mut total_brand_pass = 0usize;
    let mut total_brand = 0usize;
    let mut total_content_pass = 0usize;
    let mut total_content = 0usize;
    let mut total_ranks = 0usize;
    let mut total_mrr = 0.0f64;

    for l in 0..levels {
        let start = l * per_level;
        let slice = &cases[start..start + per_level];
        let mut pass = 0usize;
        let mut top1 = 0usize;
        let mut brand_pass = 0usize;
        let mut brand_n = 0usize;
        let mut content_pass = 0usize;
        let mut content_n = 0usize;
        let mut failures: Vec<serde_json::Value> = Vec::new();
        let mut level_rank_sum = 0usize;
        let mut level_mrr = 0.0f64;
        let mut failure_lines = String::new();

        for c in slice {
            let hits = index.search(&c.query, 10);
            let rank = hits
                .iter()
                .position(|(p, _)| clean_dom(&refs[*p].domain) == c.expected);
            let is_brand = c.kind == "brand";
            let limit = if is_brand { 3 } else { 5 };
            let good = rank.map(|r| r < limit).unwrap_or(false);
            let at_top1 = rank == Some(0);
            if good {
                pass += 1;
            }
            if at_top1 {
                top1 += 1;
            }
            if is_brand {
                brand_n += 1;
                if good {
                    brand_pass += 1;
                }
            } else {
                content_n += 1;
                if good {
                    content_pass += 1;
                }
            }
            if let Some(r) = rank {
                level_rank_sum += r + 1;
                level_mrr += 1.0 / (r + 1) as f64;
                total_mrr += 1.0 / (r + 1) as f64;
                total_ranks += r + 1;
            } else {
                level_rank_sum += 11;
                total_ranks += 11;
            }
            if !good {
                let tops: Vec<String> = hits
                    .iter()
                    .take(3)
                    .map(|(p, s)| format!("{} ({:.1})", clean_dom(&refs[*p].domain), s))
                    .collect();
                failure_lines.push_str(&format!(
                    "L{l:02} [{kind}] q={q:?} expected={exp} rank={rank:?} tops=[{tops}]\n",
                    l = l + 1,
                    kind = c.kind,
                    q = c.query,
                    exp = c.expected,
                    rank = rank,
                    tops = tops.join(", ")
                ));
                failures.push(serde_json::json!({
                    "level": l + 1,
                    "query": c.query,
                    "expected": c.expected,
                    "kind": c.kind,
                    "rank": rank.map(|r| r + 1),
                    "top_domains": hits.iter().take(5).map(|(p, _)| clean_dom(&refs[*p].domain)).collect::<Vec<_>>(),
                }));
            }
        }
        all_failures.push_str(&failure_lines);
        total_pass += pass;
        total_brand_pass += brand_pass;
        total_brand += brand_n;
        total_content_pass += content_pass;
        total_content += content_n;
        println!(
            "level {:02}: {pass}/{per_level} pass ({:.0}%) top1={top1} brand {brand_pass}/{brand_n} content {content_pass}/{content_n} MRR={:.2}",
            l + 1,
            100.0 * pass as f64 / per_level as f64,
            level_mrr / per_level as f64
        );
        summary.push(serde_json::json!({
            "level": l + 1,
            "total": per_level,
            "pass": pass,
            "pass_rate": pass as f64 / per_level as f64,
            "top1": top1,
            "brand_pass": brand_pass,
            "brand_total": brand_n,
            "content_pass": content_pass,
            "content_total": content_n,
            "avg_rank": level_rank_sum as f64 / per_level as f64,
            "mrr": level_mrr / per_level as f64,
            "failures": failures,
        }));
    }

    let report = serde_json::json!({
        "docs": refs.len(),
        "domains": index.domain_counts().len(),
        "levels": levels,
        "per_level": per_level,
        "queries": cases.len(),
        "pass": total_pass,
        "pass_rate": total_pass as f64 / cases.len() as f64,
        "brand_pass": total_brand_pass,
        "brand_total": total_brand,
        "content_pass": total_content_pass,
        "content_total": total_content,
        "avg_rank": total_ranks as f64 / cases.len() as f64,
        "mrr": total_mrr / cases.len() as f64,
        "level_summary": summary,
    });
    let _ = std::fs::write(&out, serde_json::to_string_pretty(&report).unwrap_or_default());
    let _ = std::fs::write(&fail_path, &all_failures);
    println!(
        "\nTOTAL: {total_pass}/{} pass ({:.1}%) | brand {total_brand_pass}/{total_brand} | content {total_content_pass}/{total_content} | avg_rank {:.2} | MRR {:.3}",
        cases.len(),
        100.0 * total_pass as f64 / cases.len() as f64,
        total_ranks as f64 / cases.len() as f64,
        total_mrr / cases.len() as f64
    );
    println!("report: {} | failures: {}", out.display(), fail_path.display());
}
