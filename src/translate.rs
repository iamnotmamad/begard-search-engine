//! Automatic translation backends used to grow the lexicon with new words.
//!
//! No API key is required: Google Translate's public `gtx` endpoint is tried
//! first, then MyMemory as a fallback. Results are validated, deduplicated
//! and merged into the file-backed `Lexicon` (see `lexicon.rs`). All network
//! calls are bounded by the caller's reqwest client timeout.

use crate::lexicon::{has_persian, LexEntry, Lexicon};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslationHit {
    pub word: String,
    pub translation: String,
    pub source_lang: String,
    pub target_lang: String,
    pub provider: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GrowReport {
    pub word: String,
    pub added: bool,
    pub entry: LexEntry,
    pub hits: Vec<TranslationHit>,
    pub error: Option<String>,
}

/// Pick the opposite language for a Persian/English word.
pub fn target_lang_for(word: &str) -> (&'static str, &'static str) {
    if has_persian(word) {
        ("fa", "en")
    } else {
        ("en", "fa")
    }
}

fn clean_translation(raw: &str) -> Option<String> {
    let t = raw.trim().replace('\n', " ");
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() || t.chars().count() > 80 {
        return None;
    }
    let low = t.to_ascii_lowercase();
    if low.contains("mymemory warning")
        || low.contains("query length limit")
        || low.contains("invalid")
        || low.contains("error")
    {
        return None;
    }
    Some(t)
}

/// Parse Google `translate_a/single?client=gtx&dt=t` JSON:
/// `[[["ترجمه","source",...], ...], null, "fa", ...]`.
pub fn parse_google_response(body: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let segs = v.get(0)?.as_array()?;
    let mut text = String::new();
    for seg in segs {
        if let Some(s) = seg.get(0).and_then(|x| x.as_str()) {
            text.push_str(s);
        }
    }
    let text = clean_translation(&text)?;
    let detected = v
        .get(2)
        .and_then(|x| x.as_str())
        .unwrap_or("auto")
        .to_string();
    Some((text, detected))
}

/// Parse MyMemory `get?q=&langpair=fa|en` JSON.
pub fn parse_mymemory_response(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    if let Some(status) = v.get("responseStatus") {
        let ok = status.as_i64() == Some(200)
            || status.as_str().map(|s| s == "200").unwrap_or(false);
        if !ok {
            return None;
        }
    }
    let text = v
        .get("responseData")?
        .get("translatedText")?
        .as_str()?;
    clean_translation(text)
}

fn build_url(base: &str, params: &[(&str, &str)]) -> Option<reqwest::Url> {
    let mut u = reqwest::Url::parse(base).ok()?;
    {
        let mut qp = u.query_pairs_mut();
        for (k, v) in params {
            qp.append_pair(k, v);
        }
    }
    Some(u)
}

/// Query Google Translate (gtx) for one word.
pub async fn google_translate(
    client: &reqwest::Client,
    word: &str,
) -> Result<TranslationHit, String> {
    let (sl, tl) = target_lang_for(word);
    let url = build_url(
        "https://translate.googleapis.com/translate_a/single",
        &[
            ("client", "gtx"),
            ("sl", "auto"),
            ("tl", tl),
            ("dt", "t"),
            ("q", word),
        ],
    )
    .ok_or("bad google url")?;
    let resp = client
        .get(url)
        .header("User-Agent", "Mozilla/5.0 (compatible; BegardBot/2.0)")
        .send()
        .await
        .map_err(|e| format!("google translate request failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("google translate HTTP {}", resp.status().as_u16()));
    }
    let body = resp.text().await.map_err(|e| e.to_string())?;
    let (translation, detected) =
        parse_google_response(&body).ok_or_else(|| "google translate parse failed".to_string())?;
    Ok(TranslationHit {
        word: word.to_string(),
        translation,
        source_lang: if detected == "auto" || detected.is_empty() {
            sl.to_string()
        } else {
            detected
        },
        target_lang: tl.to_string(),
        provider: "google".to_string(),
    })
}

/// Query MyMemory translation API for one word.
pub async fn mymemory_translate(
    client: &reqwest::Client,
    word: &str,
) -> Result<TranslationHit, String> {
    let (sl, tl) = target_lang_for(word);
    let langpair = format!("{sl}|{tl}");
    let url = build_url(
        "https://api.mymemory.translated.net/get",
        &[("q", word), ("langpair", &langpair)],
    )
    .ok_or("bad mymemory url")?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("mymemory request failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("mymemory HTTP {}", resp.status().as_u16()));
    }
    let body = resp.text().await.map_err(|e| e.to_string())?;
    let translation =
        parse_mymemory_response(&body).ok_or_else(|| "mymemory parse failed".to_string())?;
    Ok(TranslationHit {
        word: word.to_string(),
        translation,
        source_lang: sl.to_string(),
        target_lang: tl.to_string(),
        provider: "mymemory".to_string(),
    })
}

/// Try configured providers in order, collecting successful distinct results.
pub async fn translate_word(
    client: &reqwest::Client,
    word: &str,
    providers: &[String],
) -> Vec<TranslationHit> {
    let mut hits: Vec<TranslationHit> = Vec::new();
    for provider in providers {
        let res = match provider.as_str() {
            "google" => google_translate(client, word).await,
            "mymemory" => mymemory_translate(client, word).await,
            _ => continue,
        };
        if let Ok(hit) = res {
            if !hits
                .iter()
                .any(|h| crate::lexicon::canonical_key(&h.translation) == crate::lexicon::canonical_key(&hit.translation))
            {
                hits.push(hit);
            }
        }
    }
    hits
}

fn entry_from_hits(hits: &[TranslationHit]) -> LexEntry {
    let mut e = LexEntry::default();
    let Some(first) = hits.first() else {
        return e;
    };
    let src_fa = has_persian(&first.word);
    for h in hits {
        let dest_fa = has_persian(&h.translation);
        if dest_fa == src_fa {
            if !e.synonyms.contains(&h.translation) {
                e.synonyms.push(h.translation.clone());
            }
        } else if !e.translations.contains(&h.translation) {
            e.translations.push(h.translation.clone());
        }
    }
    let mut providers: Vec<&str> = hits.iter().map(|h| h.provider.as_str()).collect();
    providers.sort();
    providers.dedup();
    e.source = providers.join("+");
    e
}

/// Translate one new word and merge the result into the lexicon (dirty flag
/// set; caller saves/persists). Returns the growth report for API/CLI logs.
pub async fn grow_word(
    client: &reqwest::Client,
    lexicon: &mut Lexicon,
    word: &str,
    providers: &[String],
) -> GrowReport {
    let word = word.trim();
    if word.is_empty() || word.chars().count() > 80 {
        return GrowReport {
            word: word.to_string(),
            error: Some("empty or too long word".into()),
            ..Default::default()
        };
    }
    let existing_before = lexicon.get(word).cloned().unwrap_or_default();
    let hits = translate_word(client, word, providers).await;
    if hits.is_empty() {
        return GrowReport {
            word: word.to_string(),
            added: false,
            entry: existing_before,
            hits,
            error: Some("no translation provider returned a result".into()),
        };
    }
    let mut added = false;
    for hit in &hits {
        added |= lexicon.note_translation(word, &hit.translation, &hit.provider);
    }
    // Also store the normalized entry with a concise structured summary.
    let entry = entry_from_hits(&hits);
    added |= lexicon.merge_entry(word, &entry);
    if let Some(e) = lexicon.get(word) {
        // Keep translations in the plural `translations` field even if the
        // script comparison above classified a form as same-script.
        let mut cleaned = e.clone();
        for t in &entry.translations {
            if !cleaned.translations.contains(t) {
                cleaned.translations.push(t.clone());
            }
        }
        let _ = lexicon.merge_entry(word, &cleaned);
    }
    GrowReport {
        word: word.to_string(),
        added,
        entry: lexicon.get(word).cloned().unwrap_or_default(),
        hits,
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_language_switches_on_script() {
        assert_eq!(target_lang_for("دانشگاه"), ("fa", "en"));
        assert_eq!(target_lang_for("university"), ("en", "fa"));
    }

    #[test]
    fn google_response_parser_joins_segments() {
        let body = r#"[[["دانشگاه","university",null,null,10],[" شهید"," shahid",null,null,10]],null,"en",null,null,null,1.0,[]]"#;
        let (text, src) = parse_google_response(body).unwrap();
        assert_eq!(text, "دانشگاه شهید");
        assert_eq!(src, "en");
        assert!(parse_google_response("not json").is_none());
    }

    #[test]
    fn mymemory_parser_handles_success_and_error() {
        let ok = r#"{"responseData":{"translatedText":"university"},"responseStatus":200}"#;
        assert_eq!(parse_mymemory_response(ok).as_deref(), Some("university"));
        let err = r#"{"responseData":{"translatedText":"MYMEMORY WARNING: YOU USED ALL AVAILABLE FREE TRANSLATIONS"},"responseStatus":200}"#;
        assert!(parse_mymemory_response(err).is_none());
        let bad = r#"{"responseStatus":403,"responseData":{"translatedText":"x"}}"#;
        assert!(parse_mymemory_response(bad).is_none());
    }

    #[test]
    fn grow_word_merges_report_without_network() {
        let mut lex = Lexicon::seed();
        let hits = vec![
            TranslationHit {
                word: "کوانتوم".into(),
                translation: "quantum".into(),
                source_lang: "fa".into(),
                target_lang: "en".into(),
                provider: "google".into(),
            },
            TranslationHit {
                word: "کوانتوم".into(),
                translation: "quantum physics".into(),
                source_lang: "fa".into(),
                target_lang: "en".into(),
                provider: "mymemory".into(),
            },
        ];
        let entry = entry_from_hits(&hits);
        assert!(entry.translations.contains(&"quantum".to_string()));
        for h in &hits {
            lex.note_translation(&h.word, &h.translation, &h.provider);
        }
        assert!(lex.merge_entry("کوانتوم", &entry));
        assert!(lex.expansions("کوانتوم").iter().any(|s| s == "quantum"));
        assert!(lex.expansions("quantum").iter().any(|s| s == "کوانتوم"));
    }
}
