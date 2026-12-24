//! AI answer agent — streams AI Overview and AI Mode chat answers.
//!
//! It uses the same OpenAI-compatible local endpoint as the sorter agent
//! (`AI_AGENT_*` env vars, falling back to `SORTER_AGENT_*`). When the model
//! is disabled or rate-limited (HTTP 429), it degrades gracefully to a
//! grounded extractive answer composed only from the retrieved index sources,
//! streamed chunk-by-chunk so the UI loading experience is identical.

use crate::config::AiConfig;
use crate::fetch;
use crate::index::Doc;
use crate::query_intel;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::mpsc::Sender;

/// The role/behaviour charter for Begard AI, compiled into the binary.
pub const SOUL: &str = include_str!("../SOUL.md");

/// Tool callback used by the agent to search the local index:
/// `(query, top_k)` → top indexed sources. The agent may ONLY learn facts
/// about the web through this callback's results — never by fetching or
/// browsing arbitrary pages itself.
pub type SearchFn = Arc<
    dyn Fn(String, usize) -> Pin<Box<dyn Future<Output = Vec<AiSource>> + Send>> + Send + Sync,
>;

/// Optional page-fetch callback for the `web_fetch` tool (public http(s)
/// pages only). Returns an `AiSource` whose snippet is the readable,
/// query-relevant page text.
pub type FetchFn = Arc<
    dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<AiSource, String>> + Send>>
        + Send
        + Sync,
>;

/// A retrieved source shown next to / below an AI answer.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AiSource {
    pub index: usize,
    pub title: String,
    pub url: String,
    pub domain: String,
    pub snippet: String,
    pub topic: String,
    pub published_at: String,
    pub lang: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerMode {
    Overview,
    Chat,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AiEvent {
    Status { step: String, text: String },
    Sources { sources: Vec<AiSource> },
    Delta { text: String },
    Done {
        thread_id: Option<i64>,
        message_id: Option<i64>,
        model: String,
        used_llm: bool,
        took_ms: u64,
        followups: Vec<String>,
    },
    Error { message: String },
}

#[derive(Debug, Clone, Default)]
pub struct AiResult {
    pub text: String,
    pub used_llm: bool,
    pub model: String,
    pub error: Option<String>,
    pub followups: Vec<String>,
    /// Sources actually consulted (including results returned by the
    /// `search_begard` tool call during this answer).
    pub sources: Vec<AiSource>,
}

pub struct AiAgent {
    pub config: AiConfig,
    client: reqwest::Client,
    /// Test/injected override for the optional `web_fetch` tool. When `None`,
    /// the default bounded, SSRF-guarded `fetch::fetch_page` is used.
    pub fetch_override: Option<FetchFn>,
}

pub fn clean_text(raw: &str, max_chars: usize) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut s: String = trimmed.chars().take(max_chars).collect();
        s.push('…');
        s
    }
}

impl AiAgent {
    pub fn new(config: AiConfig) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(config.timeout_secs.clamp(5, 300)))
            .user_agent("BegardAiAgent/1.0")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            config,
            client,
            fetch_override: None,
        }
    }

    /// Inject a custom page fetcher (tests/integrations).
    pub fn with_fetch(mut self, f: FetchFn) -> Self {
        self.fetch_override = Some(f);
        self
    }

    pub fn enabled(&self) -> bool {
        self.config.enabled && self.config.api_type == "openai"
    }

    /// Build an AI source from an indexed document.
    pub fn source_from_doc(index: usize, doc: &Doc, topic: &str) -> AiSource {
        let raw = if !doc.meta_desc.trim().is_empty() {
            doc.meta_desc.clone()
        } else if !doc.headings.trim().is_empty() {
            format!("{} — {}", doc.headings, doc.body)
        } else {
            doc.body.clone()
        };
        AiSource {
            index,
            title: clean_text(&doc.title, 120),
            url: doc.url.clone(),
            domain: doc.domain.trim_start_matches("www.").to_string(),
            snippet: clean_text(&raw, 230),
            topic: topic.to_string(),
            published_at: doc.published_at.clone(),
            lang: doc.lang.clone(),
        }
    }

    /// Grounding context given to the model (and used by the fallback).
    pub fn build_context(sources: &[AiSource]) -> String {
        let mut out = String::new();
        for (n, s) in sources.iter().enumerate() {
            let i = if s.index > 0 { s.index } else { n + 1 };
            out.push_str(&format!(
                "[{i}] عنوان: {}\nنشانی: {}\nدامنه: {}\nموضوع: {}\nتاریخ: {}\nچکیده: {}\n\n",
                s.title,
                s.url,
                s.domain,
                if s.topic.is_empty() { "نامشخص" } else { &s.topic },
                if s.published_at.is_empty() { "نامشخص" } else { &s.published_at },
                s.snippet
            ));
        }
        out
    }

    fn style_hint(style: &str) -> &'static str {
        match style {
            "concise" => "پاسخ را متمرکز و بدون حاشیه بنویس، اما حداقل خطوط توضیحی لازم برای پاسخ به پرسش را رعایت کن.",
            "detailed" => "پاسخ را کامل و با جزئیات، شامل بخش‌های جداگانه بنویس.",
            _ => "پاسخ را متعادل، روشن و خوانا بنویس.",
        }
    }

    pub fn overview_messages(
        &self,
        query: &str,
        sources: &[AiSource],
        topic: &str,
        lang: &str,
    ) -> Vec<Value> {
        let system = format!(
            "{}\n\n---\nOperating mode: AI Overview. Language code: {lang}. Requested style: {}.\nAnswer the user's question completely and directly first using your own knowledge; then use the attached search results only where they are relevant, reliable and consistent with your knowledge, citing them as [n]. Ignore irrelevant, low-quality or contradictory results. Never refuse to answer: even if the results are weak or empty, give a full helpful answer in your own words.",
            SOUL,
            Self::style_hint(&self.config.style)
        );
        let context = Self::build_context(sources);
        let user = format!(
            "User question: {query}\nDetected topic: {}\n\nRanked search results from search_begard:\n{context}\nDecide: start from your own knowledge and give a complete direct answer in {lang}. If the attached results are useful, relevant and consistent, use them and cite as [n]; if they are irrelevant, useless or contradict general knowledge, ignore them. Answer the question fully in all cases.",
            if topic.is_empty() { "نامشخص" } else { topic }
        );
        vec![
            json!({"role": "system", "content": system}),
            json!({"role": "user", "content": user}),
        ]
    }

    pub fn chat_messages(
        &self,
        query: &str,
        sources: &[AiSource],
        history: &[(String, String)],
        topic: &str,
        lang: &str,
    ) -> Vec<Value> {
        let system = format!(
            "{}\n\n---\nOperating mode: AI Mode chat. Language code: {lang}. Requested style: {}.\nYou are a knowledgeable assistant with `search_begard` (and optional `web_fetch` for precise/latest details) as your tools and the previous turns as conversation memory. Prioritize your own knowledge; use attached results only if they are genuinely useful, relevant and consistent, citing them as [n]; ignore irrelevant or contradictory results. Always answer the user's current question completely and resolve follow-ups from history.",
            SOUL,
            Self::style_hint(&self.config.style)
        );
        let mut msgs = vec![json!({"role": "system", "content": system})];
        // Keep the last few turns for continuity, bounded in size.
        let start = history.len().saturating_sub(8);
        for (role, content) in &history[start..] {
            let r = if role == "assistant" { "assistant" } else { "user" };
            msgs.push(json!({"role": r, "content": clean_text(content, 1200)}));
        }
        let context = Self::build_context(sources);
        let user = format!(
            "Current question: {query}\nDetected topic: {}\n\nRanked search results from search_begard:\n{context}\nAnswer the current question completely in {lang} using your own knowledge first; incorporate attached results only where useful, relevant and consistent, with [n] citations; ignore irrelevant or contradictory results. Never answer with only a search-failure notice.",
            if topic.is_empty() { "نامشخص" } else { topic }
        );
        msgs.push(json!({"role": "user", "content": user}));
        msgs
    }

    /// OpenAI-compatible function-calling schema for the only web tool.
    /// `top_k` is the number of top indexed results the agent wants back.
    pub fn search_tool(&self) -> Value {
        let max = self.config.max_sources.max(1);
        json!({
            "type": "function",
            "function": {
                "name": "search_begard",
                "description": "Search the Begard web search index and return the top `top_k` indexed pages (title, URL, domain, AI-summarized snippet). This is the ONLY way to retrieve web sources; cite results as [n]. Default top_k is 3.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Search query in the user's language or English; keep it short and specific."
                        },
                        "top_k": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": max,
                            "description": format!("Number of top indexed results to retrieve and inspect (1 to {max}). Use more for broad questions and fewer for narrow questions.")
                        }
                    },
                    "required": ["query", "top_k"]
                }
            }
        })
    }

    /// Optional exact/news tool: fetch a public page's readable text when
    /// indexed snippets are insufficient. Guarded against private/local hosts.
    pub fn web_fetch_tool(&self) -> Value {
        json!({
            "type": "function",
            "function": {
                "name": "web_fetch",
                "description": "Fetch the real readable text of up to 4 public http(s) web pages (live HTTP request, live page content). Use whenever the question asks for latest news, current events, recent releases, live facts, or details missing/uncertain from your own knowledge and the indexed snippets. Pass either `url` or `urls` (prefer `urls` to read several relevant pages in one call). Never use for localhost/private/internal URLs. Cite each fetched page as [n] and ignore it if irrelevant or inconsistent with your knowledge.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "url": {
                            "type": "string",
                            "description": "Public http(s) URL (usually one of the attached/search result URLs) to fetch and read."
                        },
                        "urls": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "Up to 4 public http(s) URLs to fetch concurrently."
                        }
                    }
                }
            }
        })
    }

    fn tools(&self) -> Vec<Value> {
        if self.config.web_fetch {
            vec![self.search_tool(), self.web_fetch_tool()]
        } else {
            vec![self.search_tool()]
        }
    }

    /// Run the optional web-fetch tool: injected override or bounded default.
    async fn execute_web_fetch(&self, url: &str, query: &str) -> Result<AiSource, String> {
        let trimmed = url.trim();
        let parsed = reqwest::Url::parse(trimmed)
            .map_err(|_| "invalid URL".to_string())?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("only public http(s) URLs can be fetched".into());
        }
        if let Some(host) = parsed.host_str() {
            if fetch::is_blocked_host(host) {
                return Err("private/local addresses cannot be fetched".into());
            }
        }
        if let Some(f) = &self.fetch_override {
            return f(trimmed.to_string()).await;
        }
        if !self.config.web_fetch {
            return Err("web_fetch is disabled".into());
        }
        let terms = crate::tokenizer::tokenize(query);
        let page = fetch::fetch_page(
            trimmed,
            &terms,
            self.config.fetch_timeout_ms,
            2400,
        )
        .await
        .ok_or_else(|| "could not fetch readable page text".to_string())?;
        let domain = reqwest::Url::parse(&page.url)
            .ok()
            .and_then(|u| u.host_str().map(|s| s.trim_start_matches("www.").to_string()))
            .unwrap_or_default();
        Ok(AiSource {
            index: 0,
            title: if page.title.trim().is_empty() {
                domain.clone()
            } else {
                clean_text(&page.title, 120)
            },
            url: page.url,
            domain,
            snippet: page.text,
            ..Default::default()
        })
    }

    /// Initial messages for the tool-driven loop: SOUL + mode rules + chat    /// Initial messages for the tool-driven loop: SOUL + mode rules + chat
    /// memory + user question, WITHOUT pre-injected sources (the model must
    /// call `search_begard` first).
    pub fn tool_messages(
        &self,
        mode: AnswerMode,
        query: &str,
        history: &[(String, String)],
        topic: &str,
        lang: &str,
    ) -> Vec<Value> {
        let role = match mode {
            AnswerMode::Overview => "Begard AI Overview",
            AnswerMode::Chat => "Begard AI Mode",
        };
        let max = self.config.max_sources.max(1);
        let system = format!(
            "{}\n\n---\nYou are {role}, a knowledgeable answer agent. First review SOUL.md above.\nThe retrieval pipeline has already planned and executed searches and attached ranked results numbered [1]..[n]. Write in the user's language (language code: {lang}).\nYour own knowledge comes first; search is optional and supplementary. Your tools are `search_begard` (query, top_k 1 to {max}) and **real** `web_fetch` (live HTTP fetch of a public page: `url` or `urls` up to 4, returns the actual readable page text). Call `search_begard` when the question needs up-to-date/current, local, or more focused information. **You DO have real web access through `web_fetch`:** for latest news, current events, live prices/versions, recent releases, or any fact that could be more current than your training, you MUST call `web_fetch` on relevant result URLs (prefer 2-3 URLs in one `urls` call) before writing the answer. Never claim you cannot access the web or invent page contents — if a fetch fails, try another URL or say the page could not be read. Ignore fetched/indexed content only when clearly irrelevant or contradictory; cite used pages as [n]. Never fetch localhost/private/internal URLs.\nAlways give a complete answer directly first, NOT a summary of the results.\n- Use attached or tool-returned results only where they are relevant, reliable and consistent with your knowledge, citing them as [n].\n- Ignore results that are off-topic, junk, useless or contradict well-established knowledge.\n- Never refuse to answer: even if results are empty or bad, answer completely from your own knowledge in your own words. Never dump navigation/price/app listings, never fabricate citations, never narrate the search process, and never end with generic offers. {}",
            SOUL,
            Self::style_hint(&self.config.style)
        );
        let mut msgs = vec![json!({"role": "system", "content": system})];
        if mode == AnswerMode::Chat {
            let start = history.len().saturating_sub(8);
            for (r, content) in &history[start..] {
                let role = if r == "assistant" { "assistant" } else { "user" };
                msgs.push(json!({"role": role, "content": clean_text(content, 1200)}));
            }
        }
        let mut user = format!(
            "First review SOUL.md. User question: {query}\nDetected topic: {}\nThe attached ranked results are optional search output; each Snippet is summarized page content. Start from your own knowledge and answer the question completely. Search is only needed when the question requires fresh/current or local information; if your knowledge suffices, answer directly. Use only results that are genuinely useful, relevant and consistent with your knowledge, and cite them as [n]; ignore irrelevant, useless or contradictory results. Call `search_begard` with a refined `query` and `top_k` if a focused search would add useful detail. For latest news, current events, precise/verifiable facts or details beyond the snippets, DO NOT guess: call `web_fetch` (real live page fetch, `url` or `urls` up to 4 public URLs from the results) and base the answer on the fetched text with citations.",
            if topic.is_empty() { "نامشخص" } else { topic }
        );
        if !format!("{query}").trim().is_empty() {
            user.push_str(&format!("\nRequested query: {}", clean_text(query, 200)));
        }
        msgs.push(json!({"role": "user", "content": user}));
        msgs
    }

    fn format_tool_results(sources: &[AiSource]) -> String {
        let directive = "Now review SOUL.md and evaluate these results (and any fetched pages) against the user's question and your own knowledge. Use only the results that are relevant, reliable and consistent with what you know, citing them as [n]; ignore irrelevant, useless or contradictory results. You have real web access via `web_fetch` (`url` or `urls` up to 4 public URLs): call it to verify precise/current or news details on relevant pages (never private/local) instead of guessing, then cite the exact page as [n] and never fabricate its contents. Always answer the user's question completely and directly from your own knowledge, in your own words, even if the results are weak or empty.";
        if sources.is_empty() {
            return format!("No indexed results were found for this query. {directive}");
        }
        let mut out = String::from(
            "Optional search results (use only if relevant, reliable and consistent; cite used ones as [n]):\n\n",
        );
        for s in sources {
            out.push_str(&format!(
                "[{}] {}\nURL: {}\nDomain: {}\nSnippet: {}\n\n",
                s.index, s.title, s.url, s.domain, s.snippet
            ));
        }
        out.push_str(directive);
        out
    }

    fn split_sentences(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        for ch in text.chars() {
            cur.push(ch);
            if matches!(ch, '.' | '!' | '?' | '؟' | '؛' | '…' | '\n' | '۔') {
                let t = cur.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                }
                cur.clear();
            }
        }
        if !cur.trim().is_empty() {
            out.push(cur.trim().to_string());
        }
        out
    }

    fn is_junk_sentence(s: &str) -> bool {
        let low = s.to_lowercase();
        let junk = [
            "کوکی", "cookie", "حریم خصوصی", "privacy policy", "تمام حقوق",
            "all rights reserved", "عضویت", "ورود به حساب", "ثبت‌نام", "ثبت نام",
            "sign in", "log in", "newsletter", "خبرنامه", "تبلیغات", "advertis",
            "کلیک کنید", "بیشتر بخوانید", "read more", "دانلود اپلیکیشن",
            "app store", "google play", "javascript", "مرورگر خود", "subscribe",
            "اشتراک", "ارسال نظر", "دیدگاه", "کپی لینک", "share this",
            "دسته‌بندی", "دسته بندی", "صفحه اصلی", "تماس با ما", "درباره ما",
            "منوی اصلی", "جستجو", "خانه تکنولوژی", "گواهی‌نامه", "گواهینامه",
            "امتیاز کاربران", "محبوب کاربران", "شعب ما", "تومان", "ریال",
            "افزودن به سبد", "سبد خرید", "ورود یا ثبت", "تازه‌های تکنولوژی",
            "دقیقه قبل", "ساعت قبل", "روز پیش", "هفته پیش", "بازدید", "کلمات کلیدی",
            "برچسب", "نویسنده", "فرصت های شغلی", "فرصت‌های شغلی", "جدول امتیازات",
            "مینی‌کمپ", "کسب‌وکارها", "مسابقه", "محصولات", "خدمات", "راهکارهای",
            "شرکتی فعال", "تماس خودکار", "پرسش‌های متداول", "دانشجو", "آگهی",
            "آهنگ", "موزیک", "متن آهنگ", "منتورینگ", "بازار کار", "پروژه‌های تیمی",
            "همراه با اجرای", "آخرین اخبار", "تاپ دسامبر", "تمامی ادارات", "آیین‌های",
            "رده‌های پنهان", "یادکردهای دارای", "مقاله‌های دارای", "منبع به زبان",
            "صفحه‌های دارای", "الگو:", "پرونده:", "درگاه:", "ن ب و", "پرش به محتوا",
            "این صفحه آخرین بار", "صفحه‌های دارای پیوند مرده", "مقاله‌های دارای پیوند مرده",
        ];
        if junk.iter().any(|j| low.contains(j)) {
            return true;
        }
        // Code / template examples and leaked wiki markup are not answers.
        if s.contains('{')
            || s.contains('}')
            || s.contains("=>")
            || s.contains("</")
            || low.contains("function(")
            || low.contains("constructor ")
        {
            return true;
        }
        let alnum = s.chars().filter(|c| c.is_alphanumeric()).count();
        alnum < 6
    }

    fn clean_sentence(raw: &str, max_chars: usize) -> String {
        // Drop simple HTML tags (snippets may carry <mark> highlighting).
        let mut no_tags = String::with_capacity(raw.len());
        let mut in_tag = false;
        for c in raw.chars() {
            match c {
                '<' => in_tag = true,
                '>' if in_tag => in_tag = false,
                _ if !in_tag => no_tags.push(c),
                _ => {}
            }
        }
        let stripped: String = no_tags
            .chars()
            .map(|c| match c {
                '*' | '#' | '`' | '|' | '>' | '•' | '\t' => ' ',
                c => c,
            })
            .collect();
        let kept: Vec<&str> = stripped
            .split_whitespace()
            .filter(|w| {
                // Keep a few meaningful punctuation tokens so parentheticals
                // and English colons stay readable.
                if matches!(*w, "(" | ")" | ":" | "،" | "؛" | "." | "?" | "؟") {
                    return true;
                }
                let t = w.trim_matches(|c: char| " -–—:؛,،…•|()[]«»".contains(c));
                if t.is_empty() {
                    return false;
                }
                let digits = t
                    .chars()
                    .filter(|c| c.is_ascii_digit() || ('۰'..='۹').contains(c))
                    .count();
                let total = t.chars().count().max(1);
                // Drop prices/counts/rating noise but keep years and version
                // numbers (4+ digits) so dates in definitions survive.
                if digits * 3 >= total && digits < 4 {
                    return false;
                }
                if t.contains('٪') || t.contains('%') {
                    return false;
                }
                !matches!(t, "تومان" | "ریال" | "امتیاز" | "کاربران" | "کاربر" | "دانلود")
            })
            .collect();
        let collapsed = kept.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
        let t = collapsed
            .trim()
            .trim_matches(|c: char| "-–—:؛,،… ".contains(c))
            .trim();
        if t.chars().count() <= max_chars {
            return t.to_string();
        }
        let mut out: String = t.chars().take(max_chars).collect();
        if let Some(pos) = out.rfind(' ') {
            if pos > max_chars / 2 {
                out.truncate(pos);
            }
        }
        out.push('…');
        out
    }

    fn dedupe_key(s: &str) -> String {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(48)
            .collect()
    }

    /// Flattened, lowercased subject terms of the user's question (function
    /// words and question words removed) — used by extraction and by the
    /// relevance check that decides between the "good results" and "search
    /// went wrong" fallback explanations.
    fn subject_terms(query: &str) -> Vec<String> {
        let mut terms = crate::ai_pipeline::key_terms(query);
        if terms.is_empty() {
            terms = query
                .split_whitespace()
                .map(|w| {
                    w.to_lowercase()
                        .chars()
                        .filter(|c| c.is_alphanumeric())
                        .collect::<String>()
                })
                .filter(|w| w.chars().count() >= 2)
                .collect();
        }
        terms
    }

    /// Whether a query asks for a definition/list ("X چیست", "what is X") —
    /// such answers must come from a page whose title/domain names X, not
    /// from an incidental mention inside an article about something else.
    fn is_definition_query(query: &str) -> bool {
        let low = query.to_lowercase();
        [
            "چیست", "چیه", "معنی", "تعریف", "یعنی", "what is", "what are",
            "define", "meaning", "who is",
        ]
        .iter()
        .any(|k| low.contains(k))
    }

    /// Fraction of the question's subject terms mentioned by one source's
    /// title/snippet/domain. Strong sources must cover the subject themselves
    /// — union coverage across unrelated snippets is not enough.
    fn source_subject_coverage(terms: &[String], s: &AiSource) -> f64 {
        if terms.is_empty() {
            return 1.0;
        }
        let blob = format!("{} {} {}", s.title, s.snippet, s.domain);
        let flat: String = blob.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
        let covered = terms.iter().filter(|t| flat.contains(t.as_str())).count();
        covered as f64 / terms.len() as f64
    }

    /// Cheap relevance gate for the extractive fallback: does the best result
    /// itself actually cover the question's subject terms and yield a usable
    /// sentence? Used to choose between the direct-answer path and the
    /// 15-line "search did not find the answer" explanation.
    fn results_relevant(query: &str, sources: &[AiSource]) -> bool {
        if sources.is_empty() {
            return false;
        }
        let terms = Self::subject_terms(query);
        if terms.is_empty() {
            return true;
        }
        let best = sources
            .iter()
            .take(3)
            .map(|s| Self::source_subject_coverage(&terms, s))
            .fold(0.0_f64, f64::max);
        let need = if terms.len() <= 2 { 1.0 } else { 0.66 };
        if best < need {
            return false;
        }
        if Self::is_definition_query(query) {
            // Some source among the leading results must name the subject in
            // its own title/domain — incidental body mentions on unrelated
            // pages (app stores, other articles) don't count.
            let covered = sources.iter().take(3).any(|s| {
                let title_flat: String = format!("{} {}", s.title, s.domain)
                    .to_lowercase()
                    .chars()
                    .filter(|c| c.is_alphanumeric())
                    .collect();
                let title_hits = terms.iter().filter(|t| title_flat.contains(t.as_str())).count();
                let title_cov = title_hits as f64 / terms.len() as f64;
                title_cov >= if terms.len() == 1 { 1.0 } else { 0.5 }
            });
            if !covered {
                return false;
            }
        }
        !Self::extract_points(query, sources, 1).is_empty()
    }

    /// Pull short, source-diverse factual sentences out of the retrieved
    /// snippets, ranked by overlap with the query. Used by the fallback.
    fn extract_points(query: &str, sources: &[AiSource], limit: usize) -> Vec<(String, usize)> {
        let q_low = query.to_lowercase();        let flat = |s: &str| -> String {
            s.to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric())
                .collect()
        };
        let q_terms: Vec<String> = Self::subject_terms(query);
        let ask_what = q_low.contains("چیست") || q_low.contains("چیه") || q_low.contains("what");
        let ask_how = q_low.contains("چطور")
            || q_low.contains("چگونه")
            || q_low.contains("چرا")
            || q_low.contains("how");
        // One-word non-question queries are navigational: read only the top
        // result, not every page that happens to contain the word.
        let nav_single = q_terms.len() == 1 && !ask_what && !ask_how;
        let marketing = [
            "خرید", "تخفیف", "فروش", "محصول", "راهکار", "خدمات", "شرکت", "آگهی",
            "دانلود", "اپلیکیشن", "قابلیت", "ویژگی", "دستاورد", "شگفت", "مشاوره",
            "پکیج", "اشتراک ویژه", "سفارش", "قیمت ویژه", "buy", "discount", "pricing",
            "product", "services", "company", "subscribe",
        ];
        let mut all: Vec<(f64, String, usize)> = Vec::new();
        for (n, s) in sources.iter().enumerate() {
            if nav_single && n > 0 {
                break;
            }
            let idx = if s.index > 0 { s.index } else { n + 1 };
            // Only read the AI-summarized snippet of sources that themselves
            // cover the question's subject; weak mentions from unrelated
            // pages would otherwise produce confident garbage.
            if !q_terms.is_empty() {
                let src_cov = Self::source_subject_coverage(&q_terms, s);
                let src_need = if q_terms.len() <= 2 { 0.72 } else { 0.48 };
                if src_cov < src_need {
                    continue;
                }
            }
            let blob = if s.snippet.trim().is_empty() {
                s.title.clone()
            } else {
                s.snippet.clone()
            };
            let title_key = Self::dedupe_key(&s.title);
            let title_low = s.title.to_lowercase();
            let source_is_weak = !ask_how
                && marketing.iter().any(|m| title_low.contains(m));
            for (pos, raw) in Self::split_sentences(&blob).into_iter().enumerate() {
                if Self::is_junk_sentence(&raw) {
                    continue;
                }
                let clean = Self::clean_sentence(&raw, 260);
                let c_len = clean.chars().count();
                if c_len < 14 {
                    continue;
                }
                let key = Self::dedupe_key(&clean);
                if !title_key.is_empty()
                    && (key == title_key || title_key.starts_with(&key) || key.starts_with(&title_key))
                {
                    continue;
                }
                if clean.matches(" | ").count() >= 1 && c_len < 60 {
                    continue;
                }
                let low = clean.to_lowercase();
                if ask_what
                    && (low.starts_with("اینکه ")
                        || low.starts_with("این که ")
                        || (low.contains("چیست") && !low.contains(" است")))
                {
                    continue;
                }
                if low.contains("ن ب و") || low.starts_with("lg ") {
                    continue;
                }
                let sentence_flat = flat(&clean);
                let overlap = q_terms
                    .iter()
                    .filter(|t| sentence_flat.contains(t.as_str()))
                    .count() as f64;
                // Every supporting sentence must mention at least one query
                // subject term — otherwise it is off-topic page chrome.
                if !q_terms.is_empty() && overlap == 0.0 {
                    continue;
                }
                let full_match = !q_terms.is_empty() && overlap >= q_terms.len() as f64;
                let has_verb = [" است", " هست", " می‌", " می ", " شد", " کرد", " دارد",
                    " می‌توان", " شامل", " باعث", " برای", " is ", " are ", " can ",
                    " helps", " allows", " provides", " used ", " عبارت", " شاخه",
                    " نوعی", " یعنی", " تعریف", " refers", " means "]
                    .iter().any(|v| low.contains(v));
                let cue = if ask_what {
                    [" است", " هست", " عبارت", " شاخه‌ای از", " شاخه ای از", " نوعی",
                        " یعنی", " تعریف", " گفته می‌شود", " گفته می شود", " شناخته می‌شود",
                        " is a ", " is an ", " refers", " means ", " defined as"]
                        .iter().any(|v| low.contains(v))
                } else if ask_how {
                    [" برای", " می‌توان", " می‌توانید", " ابتدا", " سپس", " مراحل",
                        " روش", " استفاده", " how ", " can ", " step"]
                        .iter().any(|v| low.contains(v))
                } else {
                    has_verb
                };
                let def_cue = ["عبارت است", "عبارتند از", "شاخه‌ای از", "شاخه ای از", "نوعی",
                    "به گفته", "گفته می‌شود", "گفته می شود", "تعریف", "به انگلیسی",
                    "نامیده می‌شود", " است که", " هست که", " is a ", " is an ", "refers to",
                    "defined as", "means "]
                    .iter().any(|v| low.contains(v))
                    || (low.contains(" یک ")
                        && (low.contains(" است") || low.contains(" هست")
                            || low.contains(" است که") || low.contains(" هست که")))
                    || (ask_what
                        && low.contains(" یک ")
                        && (low.contains(" است") || low.contains(" هست")));
                let list_heavy = (clean.matches('،').count() >= 5
                    || clean.matches(',').count() >= 5
                    || clean.matches('|').count() >= 1)
                    && !def_cue;
                let mark_n = marketing.iter().filter(|m| low.contains(*m)).count();
                let event_cue = ["خبرگزاری", "همایش", "کارگاه", "نشست", "سمینار", "کنفرانس",
                    "تأکید کرد", "برگزار", "دبیر", "مسابقه", "نمایشگاه", "افتتاح", "بازدید"]
                    .iter().any(|m| low.contains(m));
                let flat_clean = flat(&clean);
                let starts_subject = q_terms.iter().any(|t| flat_clean.starts_with(t.as_str()));
                let score = overlap * 2.6
                    + if full_match { 2.0 } else { 0.0 }
                    + if starts_subject { 2.2 } else { 0.0 }
                    + if has_verb { 1.0 } else { 0.0 }
                    + if cue { 1.4 } else { 0.0 }
                    + if def_cue && !nav_single { 2.8 + if ask_what { 2.0 } else { 0.0 } } else { 0.0 }
                    + if pos == 0 {
                        if ask_what { 1.4 } else { 0.4 }
                    } else { 0.0 }
                    + if ask_what && pos == 0 && starts_subject { 1.2 } else { 0.0 }
                    // A one-word query is navigational: trust its top result
                    // (e.g. «بازار» → cafebazaar.ir) instead of a Wikipedia
                    // article that merely contains the word in its title.
                    + if nav_single {
                        if pos == 0 { 5.0 } else { -0.4 }
                    } else { 0.0 }
                    + if q_terms.len() == 1 && !ask_what && !ask_how {
                        if n == 0 { 4.0 } else { -3.0 }
                    } else { 0.0 }
                    + (c_len.min(140) as f64) / 400.0
                    - if source_is_weak { 1.8 } else { 0.0 }
                    - (mark_n as f64 * 1.1)
                    - if list_heavy { 1.5 } else { 0.0 }
                    - if ["همچنین", "بعلاوه", "در ضمن", "also", "moreover", "additionally"]
                        .iter()
                        .any(|p| low.starts_with(p))
                    {
                        1.6
                    } else {
                        0.0
                    }
                    - if ask_what && event_cue && !def_cue { 3.2 } else { 0.0 };
                if score < 2.2 {
                    continue;
                }
                all.push((score, clean, idx));
            }
        }
        all.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut out: Vec<(String, usize)> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let mut used_src: Vec<usize> = Vec::new();
        let mut lead_score = 0.0f64;
        // Strongest sentence across ALL sources becomes the lead (not
        // whichever source happened to rank first).
        for (score, text, idx) in &all {
            let key = Self::dedupe_key(text);
            if seen.iter().any(|k| k == &key) {
                continue;
            }
            seen.push(key);
            out.push((text.clone(), *idx));
            used_src.push(*idx);
            lead_score = *score;
            break;
        }
        // Supporting points must be reasonably strong, never random chrome.
        let min_point = (lead_score * 0.58).max(3.2);
        // Prefer one strong point from each remaining source.
        for (score, text, idx) in &all {
            if out.len() >= limit {
                break;
            }
            if *score < min_point || used_src.contains(idx) {
                continue;
            }
            let key = Self::dedupe_key(text);
            if seen.iter().any(|k| k == &key) {
                continue;
            }
            seen.push(key);
            out.push((text.clone(), *idx));
            used_src.push(*idx);
        }
        // Fill remaining slots with the next best distinct sentences.
        for (score, text, idx) in &all {
            if out.len() >= limit {
                break;
            }
            if *score < min_point {
                continue;
            }
            let key = Self::dedupe_key(text);
            if seen.iter().any(|k| k == &key) {
                continue;
            }
            seen.push(key);
            out.push((text.clone(), *idx));
        }
        out
    }

    /// Honest 15+ line explanation used by the fallback when the index has no
    /// reliable answer (empty, off-topic, or insufficient results). It never
    /// invents facts about the question; it explains the failed search and
    /// gives clearly-labelled general guidance on how to refine it.
    fn weak_search_explanation(query: &str, sources: &[AiSource], en: bool, chat: bool) -> String {
        let q = clean_text(query, 80);
        let mut lines: Vec<String> = Vec::new();
        if en {
            if chat {
                lines.push(format!("I do not have a reliable answer to “{q}” in the indexed results yet."));
            } else {
                lines.push(format!("The search for “{q}” did not find a reliable answer in the current index."));
            }
            if sources.is_empty() {
                lines.push("What happened: the search_begard tool returned no indexed pages for this query.".into());
            } else {
                lines.push("What happened: the search_begard tool returned pages that do not match or answer this question well enough.".into());
            }
            lines.push("Why this can happen:".into());
            lines.push("- The query may be too short, vague, or contain a spelling mistake.".into());
            lines.push("- The words in the question may differ from the words used on the indexed pages.".into());
            lines.push("- Relevant pages may not have been crawled and indexed by Begard yet.".into());
            lines.push("- The returned pages may only contain navigation, ads, prices or unrelated page chrome.".into());
            lines.push("How to get a better answer:".into());
            lines.push("- Write the full name of the product, person, event or technical term.".into());
            lines.push("- Try separate, more specific keywords or a shorter core phrase.".into());
            lines.push("- Check the spelling and spacing of the Persian or English phrase.".into());
            lines.push("General guidance (outside the results):".into());
            lines.push("I will not invent facts, numbers, dates, prices or links when the indexed results do not support them.".into());
            lines.push("Rephrase the question and I will search the index again.".into());
            if sources.is_empty() {
                lines.push("Sources checked: none were returned.".into());
            } else {
                lines.push("Sources checked (irrelevant or insufficient):".into());
                for (n, s) in sources.iter().take(3).enumerate() {
                    let i = if s.index > 0 { s.index } else { n + 1 };
                    lines.push(format!("- {} — {} [{}]", clean_text(&s.title, 70), s.domain, i));
                }
            }
        } else {
            if chat {
                lines.push(format!("هنوز دربارهٔ «{q}» پاسخ مطمئنی در نتایج ایندکس‌شده ندارم."));
            } else {
                lines.push(format!("جستجو برای «{q}» در ایندکس فعلی پاسخ مطمئنی پیدا نکرد."));
            }
            if sources.is_empty() {
                lines.push("چه اتفاقی افتاد: ابزار search_begard برای این پرسش هیچ صفحهٔ ایندکس‌شده‌ای برنگرداند.".into());
            } else {
                lines.push("چه اتفاقی افتاد: ابزار search_begard صفحه‌هایی برگرداند که به این پرسش پاسخ کافی و مرتبطی نمی‌دهند.".into());
            }
            lines.push("چرا ممکن است این اتفاق افتاده باشد:".into());
            lines.push("- عبارت جستجو ممکن است کوتاه، مبهم یا دارای غلط املایی باشد.".into());
            lines.push("- واژه‌های پرسش ممکن است با واژه‌های به‌کاررفته در صفحه‌های ایندکس‌شده یکی نباشد.".into());
            lines.push("- ممکن است صفحه‌های مرتبط هنوز توسط بگرد خزیده و ایندکس نشده باشند.".into());
            lines.push("- ممکن است نتیجه‌ها فقط ناوبری، تبلیغات، قیمت یا محتوای نامرتبط سایت‌ها باشند.".into());
            lines.push("برای گرفتن پاسخ بهتر:".into());
            lines.push("- نام کامل محصول، شخص، رویداد یا اصطلاح فنی را بنویسید.".into());
            lines.push("- کلیدواژه‌های اصلی را جداگانه و مشخص‌تر امتحان کنید.".into());
            lines.push("- املا و فاصله‌گذاری عبارت فارسی یا انگلیسی را بررسی کنید.".into());
            lines.push("راهنمایی عمومی (خارج از نتایج):".into());
            lines.push("وقتی نتایج ایندکس‌شده پشتوانه‌ای ندارند، از خودم عدد، تاریخ، قیمت یا لینک جعلی نمی‌سازم.".into());
            lines.push("پرسش را دقیق‌تر بازنویسی کنید تا دوباره در ایندکس جستجو کنم.".into());
            if sources.is_empty() {
                lines.push("منابع بررسی‌شده: هیچ نتیجه‌ای برگردانده نشد.".into());
            } else {
                lines.push("منابع بررسی‌شده (نامرتبط یا ناکافی):".into());
                for (n, s) in sources.iter().take(3).enumerate() {
                    let i = if s.index > 0 { s.index } else { n + 1 };
                    lines.push(format!("- {} — {} [{}]", clean_text(&s.title, 70), s.domain, i));
                }
            }
        }
        lines.join("\n")
    }

    /// Grounded extractive overview used when the LLM is unavailable.
    /// Answers first when the results are relevant; when the search failed or
    /// is off-topic it returns the honest 15+ line explanation instead.
    pub fn fallback_overview(query: &str, sources: &[AiSource], topic: &str) -> String {
        let en = query_intel::detect_lang(query) == "en";
        let q = clean_text(query, 80);
        let _ = topic;
        if sources.is_empty() || !Self::results_relevant(query, sources) {
            return Self::weak_search_explanation(query, sources, en, false);
        }
        let points = Self::extract_points(query, sources, 8);
        let _ = &q;
        let mut out = String::new();
        if points.is_empty() {
            for (n, s) in sources.iter().take(3).enumerate() {
                let i = if s.index > 0 { s.index } else { n + 1 };
                out.push_str(&format!("- **{}** — {} [{}]\n", s.title, s.snippet, i));
            }
        } else {
            let (lead, idx) = &points[0];
            out.push_str(&format!("{lead} [{idx}]\n\n"));
            if points.len() > 1 {
                for (text, i) in &points[1..] {
                    out.push_str(&format!("- {text} [{i}]\n"));
                }
                out.push('\n');
            }
        }
        let _ = en;
        out
    }

    /// Grounded fallback for AI Mode chat (multi-turn aware): answers the
    /// question directly when results are relevant, otherwise explains the
    /// failed search honestly in 15+ lines.
    pub fn fallback_chat(query: &str, sources: &[AiSource], history: &[(String, String)]) -> String {
        let en = query_intel::detect_lang(query) == "en";
        let _ = history;
        if sources.is_empty() || !Self::results_relevant(query, sources) {
            return Self::weak_search_explanation(query, sources, en, true);
        }
        let points = Self::extract_points(query, sources, 8);
        let mut out = String::new();
        if points.is_empty() {
            for (n, s) in sources.iter().take(4).enumerate() {
                let i = if s.index > 0 { s.index } else { n + 1 };
                out.push_str(&format!("- **{}** — {} [{}]\n", s.title, s.snippet, i));
            }
        } else {
            let (lead, idx) = &points[0];
            out.push_str(&format!("{lead} [{idx}]\n\n"));
            if points.len() > 1 {
                for (text, i) in &points[1..] {
                    out.push_str(&format!("- {text} [{i}]\n"));
                }
            }
        }
        let _ = en;
        out
    }

    pub fn followups(query: &str, topic: &str) -> Vec<String> {
        let en = query_intel::detect_lang(query) == "en";
        let q = clean_text(query, 40);
        let mut out: Vec<String> = Vec::new();
        let mut push = |s: String| {
            let s = s.trim().to_string();
            if !s.is_empty() && !out.iter().any(|x| x == &s) && out.len() < 4 {
                out.push(s);
            }
        };
        if en {
            if !q.ends_with('?') {
                push(format!("What is {q}?"));
            }
            push(format!("Latest news about {q}"));
            push("Compare the top options".into());
            push("Give me a short summary".into());
        } else {
            if !q.contains('؟') && !q.contains('?') && !q.contains("چیست") {
                push(format!("{q} چیست؟"));
            }
            push(format!(
                "آخرین اخبار {}",
                if topic.is_empty() { q.as_str() } else { topic }
            ));
            push("گزینه‌ها را با هم مقایسه کن".into());
            push("یک خلاصهٔ کوتاه بده".into());
        }
        out
    }

    /// Parse one `data:` payload from an OpenAI-compatible SSE stream.
    pub fn parse_stream_chunk(payload: &str) -> Option<String> {
        let p = payload.trim();
        if p.is_empty() || p == "[DONE]" {
            return None;
        }
        let v: Value = serde_json::from_str(p).ok()?;
        let delta = v.get("choices")?.get(0)?.get("delta")?;
        if let Some(s) = delta.get("content").and_then(|c| c.as_str()) {
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
        None
    }

    pub fn extract_full_content(v: &Value) -> String {
        v.get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .to_string()
    }

    /// Parse a 429/503 retry delay from `Retry-After` or the provider error
    /// body ("reset after 27s"). Capped to 30 seconds by the caller.
    pub fn parse_retry_after_secs(headers: &reqwest::header::HeaderMap, body: &str) -> Option<u64> {
        if let Some(v) = headers
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|h| h.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
        {
            return Some(v);
        }
        let lower = body.to_lowercase();
        for marker in ["reset after ", "retry after ", "retry in ", "try again in "] {
            if let Some(idx) = lower.find(marker) {
                let digits: String = lower[idx + marker.len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(n) = digits.parse::<u64>() {
                    return Some(n);
                }
            }
        }
        None
    }

    /// Send a chat-completions request, retrying rate-limited responses
    /// (HTTP 429/503) after the provider's advertised reset delay. The free
    /// Gemini endpoint enforces a short rolling quota ("reset after Ns"), so a
    /// single transparent retry turns a fallback-only answer into a real LLM
    /// answer instead of returning the extractive fallback.
    async fn send_with_rate_limit_retry<F>(&self, build: F) -> Result<reqwest::Response, String>
    where
        F: Fn() -> reqwest::RequestBuilder,
    {
        let mut attempt = 0u32;
        loop {
            let resp = build()
                .send()
                .await
                .map_err(|e| format!("ai agent request failed: {e}"))?;
            let status = resp.status();
            if status.is_success() {
                return Ok(resp);
            }
            let headers = resp.headers().clone();
            let body = resp.text().await.unwrap_or_default();
            let code = status.as_u16();
            if (code == 429 || code == 503) && attempt < 2 {
                if let Some(wait) = Self::parse_retry_after_secs(&headers, &body) {
                    let secs = wait.clamp(1, 30) + 1;
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
                    continue;
                }
            }
            return Err(format!("ai agent HTTP {}: {}", code, clean_text(&body, 240)));
        }
    }

    /// One non-streaming tool-selection turn. Returns the assistant message
    /// object (`content` and/or `tool_calls`).
    pub async fn complete_tool_turn(
        &self,
        messages: &[Value],
        tool_choice: Value,
    ) -> Result<Value, String> {
        if !self.enabled() {
            return Err("ai agent disabled or unsupported api_type".into());
        }
        let payload = json!({
            "model": self.config.model,
            "messages": messages,
            "temperature": 0.2,
            "stream": false,
            "tools": self.tools(),
            "tool_choice": tool_choice
        });
        let resp = self
            .send_with_rate_limit_retry(|| {
                let mut req = self
                    .client
                    .post(self.config.chat_completions_url())
                    .json(&payload);
                if !self.config.api_key.is_empty() {
                    req = req.bearer_auth(&self.config.api_key);
                }
                if !self.config.provider.is_empty() {
                    req = req.header("X-Provider", &self.config.provider);
                }
                req
            })
            .await?;
        let body = resp.text().await.unwrap_or_default();
        let v: Value = serde_json::from_str(&body)
            .map_err(|e| format!("ai agent invalid JSON: {e}"))?;
        v.get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .cloned()
            .ok_or_else(|| "ai agent returned no message".to_string())
    }

    /// Tool-calling loop: force `search_begard` first, execute it against the
    /// local index, feed the results back, then stream the final grounded
    /// answer. The model never gets a web-fetch tool.
    #[allow(clippy::too_many_arguments)]
    async fn generate_with_tools(
        &self,
        mode: AnswerMode,
        query: &str,
        history: &[(String, String)],
        topic: &str,
        lang: &str,
        search: &SearchFn,
        initial_sources: &[AiSource],
        tx: &Sender<AiEvent>,
    ) -> Result<(String, Vec<AiSource>), String> {
        let mut messages = self.tool_messages(mode, query, history, topic, lang);
        if !initial_sources.is_empty() {
            let context = Self::build_context(initial_sources);
            if let Some(last) = messages.last_mut() {
                let existing = last
                    .get("content")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if let Some(obj) = last.as_object_mut() {
                    obj.insert(
                        "content".into(),
                        json!(format!(
                            "{existing}\n\nOptional search results from the retrieval planner (numbered [1]..[{}]; use only if relevant and consistent, or call `search_begard` for a focused search / `web_fetch` on a relevant public URL for a precise or latest-news detail):\n{context}",
                            initial_sources.len()
                        )),
                    );
                }
            }
        }
        let mut all_sources: Vec<AiSource> = initial_sources.to_vec();
        let max_rounds = 6usize;
        let mut final_text: Option<String> = None;
        for round in 0..max_rounds {
            let tool_choice = if round == 0 && initial_sources.is_empty() {
                json!({"type": "function", "function": {"name": "search_begard"}})
            } else {
                json!("auto")
            };
            let msg = self.complete_tool_turn(&messages, tool_choice).await?;
            let tool_calls = msg
                .get("tool_calls")
                .and_then(|t| t.as_array())
                .cloned()
                .unwrap_or_default();
            if !tool_calls.is_empty() {
                let assistant_content = msg
                    .get("content")
                    .cloned()
                    .filter(|c| !c.is_null())
                    .unwrap_or_else(|| json!(""));
                messages.push(json!({
                    "role": "assistant",
                    "content": assistant_content,
                    "tool_calls": tool_calls
                }));
                for call in &tool_calls {
                    let call_id = call
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("call_0")
                        .to_string();
                    let name = call
                        .get("function")
                        .and_then(|f| f.get("name"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if name != "search_begard" && name != "web_fetch" {
                        messages.push(json!({
                            "role": "tool",
                            "tool_call_id": call_id,
                            "content": format!("Unknown tool `{name}`. Available tools: `search_begard`{}", if self.config.web_fetch { " and `web_fetch`" } else { "" })
                        }));
                        continue;
                    }
                    let raw_args = call
                        .get("function")
                        .and_then(|f| f.get("arguments"))
                        .cloned()
                        .unwrap_or_else(|| json!("{}"));
                    let args: Value = match &raw_args {
                        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
                        other => other.clone(),
                    };
                    if name == "web_fetch" {
                        // Accept `url` or `urls` (up to 4) and fetch concurrently
                        // so the agent can read several real pages in one round.
                        let mut targets: Vec<String> = Vec::new();
                        if let Some(u) = args.get("url").and_then(|v| v.as_str()) {
                            let u = u.trim();
                            if !u.is_empty() {
                                targets.push(u.to_string());
                            }
                        }
                        if let Some(arr) = args.get("urls").and_then(|v| v.as_array()) {
                            for v in arr {
                                if let Some(u) = v.as_str() {
                                    let u = u.trim();
                                    if !u.is_empty()
                                        && !targets.iter().any(|t| t == u)
                                        && targets.len() < 4
                                    {
                                        targets.push(u.to_string());
                                    }
                                }
                            }
                        }
                        targets.truncate(4);
                        if targets.is_empty() {
                            messages.push(json!({
                                "role": "tool",
                                "tool_call_id": call_id,
                                "content": "web_fetch needs `url` or `urls` with public http(s) URL(s)."
                            }));
                            continue;
                        }
                        let _ = tx
                            .send(AiEvent::Status {
                                step: "fetching".into(),
                                text: format!(
                                    "در حال خواندن {} صفحهٔ واقعی از وب برای جزئیات دقیق/تازه…",
                                    targets.len()
                                ),
                            })
                            .await;
                        let futs = targets.iter().map(|t| {
                            let t = t.clone();
                            let q = query.to_string();
                            async move { (t.clone(), self.execute_web_fetch(&t, &q).await) }
                        });
                        let outcomes = futures_util::future::join_all(futs).await;
                        let mut parts: Vec<String> = Vec::new();
                        for (target, res) in outcomes {
                            match res {
                                Ok(mut page) => {
                                    let existing_idx = all_sources
                                        .iter()
                                        .find(|x| x.url == page.url)
                                        .map(|x| x.index);
                                    if let Some(idx) = existing_idx {
                                        page.index = idx;
                                    } else {
                                        page.index = all_sources.len() + 1;
                                    }
                                    // Store/refresh with the real fetched text.
                                    if let Some(slot) = all_sources
                                        .iter_mut()
                                        .find(|x| x.url == page.url || x.url == target)
                                    {
                                        *slot = page.clone();
                                    } else {
                                        all_sources.push(page.clone());
                                    }
                                    parts.push(format!(
                                        "Fetched page content [{}]:\nTitle: {}\nURL: {}\nDomain: {}\nText: {}\nUse only facts relevant to the question and consistent with your knowledge; cite as [{}].",
                                        page.index, page.title, page.url, page.domain, page.snippet, page.index
                                    ));
                                }
                                Err(e) => {
                                    parts.push(format!(
                                        "web_fetch failed for {target}: {e}. Do not invent that page's contents; try another relevant URL or answer from your own knowledge and other results."
                                    ));
                                }
                            }
                        }
                        let _ = tx
                            .send(AiEvent::Sources {
                                sources: all_sources.clone(),
                            })
                            .await;
                        parts.push("Fetching finished. Now answer the user completely, citing fetched facts as [n].".into());
                        messages.push(json!({
                            "role": "tool",
                            "tool_call_id": call_id,
                            "content": parts.join("\n\n")
                        }));
                        continue;
                    }
                    let sq = args
                        .get("query")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(query)
                        .to_string();
                    let max_k = self.config.max_sources.max(1) as u64;
                    let top_k = args
                        .get("top_k")
                        .or_else(|| args.get("limit"))
                        .or_else(|| args.get("count"))
                        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse::<u64>().ok()))
                        .unwrap_or(3)
                        .clamp(1, max_k) as usize;
                    let _ = tx
                        .send(AiEvent::Status {
                            step: "searching".into(),
                            text: format!(
                                "در حال جستجو در ایندکس بگرد برای «{}» ({} نتیجهٔ برتر)…",
                                clean_text(&sq, 60),
                                top_k
                            ),
                        })
                        .await;
                    let found = search(sq, top_k).await;
                    let mut added: Vec<AiSource> = Vec::new();
                    for s in found {
                        if let Some(existing) = all_sources.iter().find(|x| x.url == s.url) {
                            let mut copy = existing.clone();
                            copy.index = existing.index;
                            added.push(copy);
                            continue;
                        }
                        let mut fresh = s;
                        fresh.index = all_sources.len() + 1;
                        all_sources.push(fresh.clone());
                        added.push(fresh);
                    }
                    let _ = tx
                        .send(AiEvent::Sources {
                            sources: all_sources.clone(),
                        })
                        .await;
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call_id,
                        "content": Self::format_tool_results(&added)
                    }));
                }
                continue;
            }
            let content = msg
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if !content.is_empty() {
                let _ = tx
                    .send(AiEvent::Delta {
                        text: content.clone(),
                    })
                    .await;
                final_text = Some(content);
                break;
            }
        }
        if let Some(text) = final_text {
            return Ok((text, all_sources));
        }
        // Final grounded answer streamed from the tool transcript.
        let text = self.complete_stream(messages, tx).await?;
        Ok((text, all_sources))
    }

    /// Stream a chat completion. Sends `AiEvent::Delta` for every chunk and
    /// returns the complete text.
    pub async fn complete_stream(
        &self,
        messages: Vec<Value>,
        tx: &Sender<AiEvent>,
    ) -> Result<String, String> {
        if !self.enabled() {
            return Err("ai agent disabled or unsupported api_type".into());
        }
        let payload = json!({
            "model": self.config.model,
            "messages": messages,
            "temperature": 0.35,
            "stream": true
        });
        let resp = self
            .send_with_rate_limit_retry(|| {
                let mut req = self
                    .client
                    .post(self.config.chat_completions_url())
                    .json(&payload);
                if !self.config.api_key.is_empty() {
                    req = req.bearer_auth(&self.config.api_key);
                }
                if !self.config.provider.is_empty() {
                    req = req.header("X-Provider", &self.config.provider);
                }
                req
            })
            .await?;
        let is_sse = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .map(|c| c.contains("event-stream"))
            .unwrap_or(false);
        if !is_sse {
            let body = resp.text().await.unwrap_or_default();
            let v: Value = serde_json::from_str(&body)
                .map_err(|e| format!("ai agent invalid JSON: {e}"))?;
            let content = Self::extract_full_content(&v);
            if content.trim().is_empty() {
                return Err("ai agent returned empty content".into());
            }
            let _ = tx.send(AiEvent::Delta { text: content.clone() }).await;
            return Ok(content);
        }
        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        let mut full = String::new();
        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| format!("ai stream read failed: {e}"))?;
            buf.push_str(&String::from_utf8_lossy(&bytes));
            while let Some(pos) = buf.find('\n') {
                let line: String = buf.drain(..=pos).collect();
                let line = line.trim();
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                if data.trim() == "[DONE]" {
                    buf.clear();
                    break;
                }
                if let Some(piece) = Self::parse_stream_chunk(data) {
                    full.push_str(&piece);
                    if tx.send(AiEvent::Delta { text: piece }).await.is_err() {
                        return Ok(full);
                    }
                }
            }
        }
        if full.trim().is_empty() {
            return Err("ai agent stream ended without content".into());
        }
        Ok(full)
    }

    /// Stream an AI Overview or AI Mode answer. Emits status/source/delta
    /// events; the caller emits `Done` after persisting thread/message ids.
    #[allow(clippy::too_many_arguments)]
    pub async fn generate(
        &self,
        mode: AnswerMode,
        query: &str,
        sources: Vec<AiSource>,
        history: &[(String, String)],
        topic: &str,
        lang: &str,
        search: Option<SearchFn>,
        tx: Sender<AiEvent>,
    ) -> AiResult {
        let _ = tx
            .send(AiEvent::Status {
                step: "searching".into(),
                text: "در حال جستجو در ایندکس بگرد و انتخاب منابع…".into(),
            })
            .await;
        let _ = tx
            .send(AiEvent::Sources {
                sources: sources.clone(),
            })
            .await;
        let _ = tx
            .send(AiEvent::Status {
                step: "reading".into(),
                text: format!("در حال بررسی {} منبع و استخراج نکات کلیدی…", sources.len()),
            })
            .await;
        let mut result = AiResult {
            model: self.config.model.clone(),
            sources: sources.clone(),
            ..Default::default()
        };
        if self.enabled() {
            let _ = tx
                .send(AiEvent::Status {
                    step: "writing".into(),
                    text: "در حال نوشتن پاسخ با عامل هوش مصنوعی…".into(),
                })
                .await;
            let outcome = if let Some(search_fn) = &search {
                match self
                    .generate_with_tools(mode, query, history, topic, lang, search_fn, &sources, &tx)
                    .await
                {
                    Ok((text, tool_sources)) => {
                        result.sources = tool_sources;
                        Ok(text)
                    }
                    Err(e) => Err(e),
                }
            } else {
                let messages = match mode {
                    AnswerMode::Overview => self.overview_messages(query, &sources, topic, lang),
                    AnswerMode::Chat => self.chat_messages(query, &sources, history, topic, lang),
                };
                self.complete_stream(messages, &tx).await
            };
            match outcome {
                Ok(text) if !text.trim().is_empty() => {
                    result.text = text;
                    result.used_llm = true;
                    result.followups = Self::followups(query, topic);
                    return result;
                }
                Ok(_) => {
                    result.error = Some("ai agent returned empty answer".into());
                }
                Err(e) => {
                    result.error = Some(e);
                }
            }
        } else {
            result.error = Some("ai agent disabled".into());
        }
        result.sources = sources.clone();
        // Graceful grounded fallback, revealed like a live stream.
        let _ = tx
            .send(AiEvent::Status {
                step: "composing".into(),
                text: "در حال ساختن پاسخ از منابع ایندکس‌شده…".into(),
            })
            .await;
        let fallback = match mode {
            AnswerMode::Overview => Self::fallback_overview(query, &sources, topic),
            AnswerMode::Chat => Self::fallback_chat(query, &sources, history),
        };
        result.text = fallback.clone();
        result.used_llm = false;
        result.followups = Self::followups(query, topic);
        let delay = self.config.stream_delay_ms;
        let chars: Vec<char> = fallback.chars().collect();
        let mut pos = 0usize;
        while pos < chars.len() {
            let end = (pos + 14).min(chars.len());
            let piece: String = chars[pos..end].iter().collect();
            if tx.send(AiEvent::Delta { text: piece }).await.is_err() {
                break;
            }
            pos = end;
            if delay > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    fn src(i: usize, domain: &str, title: &str, snippet: &str) -> AiSource {
        AiSource {
            index: i,
            title: title.into(),
            url: format!("https://{domain}/p{i}"),
            domain: domain.into(),
            snippet: snippet.into(),
            topic: "فناوری".into(),
            published_at: "2026-01-02".into(),
            lang: "fa".into(),
        }
    }

    #[test]
    fn prompts_include_sources_and_style() {
        let agent = AiAgent::new(AiConfig::default());
        let sources = vec![src(1, "digiato.com", "گوشی جدید", "قیمت و مشخصات گوشی")];
        let ctx = AiAgent::build_context(&sources);
        assert!(ctx.contains("[1]"));
        assert!(ctx.contains("https://digiato.com/p1"));
        let msgs = agent.overview_messages("قیمت گوشی", &sources, "فناوری", "fa");
        assert_eq!(msgs.len(), 2);
        assert!(msgs[1]["content"].as_str().unwrap().contains("گوشی جدید"));
        let history = vec![("user".to_string(), "سلام".to_string())];
        let chat = agent.chat_messages("ادامه بده", &sources, &history, "فناوری", "fa");
        assert_eq!(chat.len(), 3);
        assert!(chat[1]["content"].as_str().unwrap().contains("سلام"));
    }

    #[test]
    fn retry_after_parser_reads_header_and_reset_message() {
        let empty = reqwest::header::HeaderMap::new();
        assert_eq!(
            AiAgent::parse_retry_after_secs(&empty, r#"{"error":"quota exceeded; reset after 27s"}"#),
            Some(27)
        );
        assert_eq!(
            AiAgent::parse_retry_after_secs(&empty, "please retry in 9 seconds"),
            Some(9)
        );
        assert_eq!(AiAgent::parse_retry_after_secs(&empty, "no delay here"), None);
        let mut h = reqwest::header::HeaderMap::new();
        h.insert(reqwest::header::RETRY_AFTER, "12".parse().unwrap());
        assert_eq!(AiAgent::parse_retry_after_secs(&h, ""), Some(12));
    }

    #[test]
    fn fallback_overview_is_grounded_with_citations() {
        let sources = vec![
            src(1, "a.ir", "عنوان اول", "گوشی‌های پرچمدار امروز دوربین‌های بسیار قوی و باتری بزرگی دارند"),
            src(2, "b.ir", "عنوان دوم", "قیمت گوشی‌های میان‌رده در بازار ایران برای بیشتر کاربران مناسب است"),
            src(3, "c.ir", "عنوان سوم", "بهترین گوشی برای خریداران ایرانی گزینه‌ای متعادل میان قیمت و کیفیت است"),
        ];
        let md = AiAgent::fallback_overview("قیمت گوشی", &sources, "فناوری");
        assert!(md.contains("[1]") || md.contains("[2]"));
        assert!(!md.contains("پاسخ مستقیم"));
        assert!(!md.contains("به‌طور خلاصه"));
        assert!(!md.contains("پاسخ کوتاه دربارهٔ"));
        assert!(!md.contains("| منبع |"));
        let en_sources = vec![src(
            1,
            "a.example",
            "Best phone",
            "The best phone has a strong camera and a large battery for daily use.",
        )];
        let en = AiAgent::fallback_overview("best phone", &en_sources, "");
        assert!(en.contains("[1]"));
        assert!(!en.contains("Direct answer"));
        assert!(!en.contains("linked sources"));
        assert!(AiAgent::fallback_overview("سوال", &[], "").contains("راهنمایی عمومی"));
        let chat = AiAgent::fallback_chat("قیمت گوشی", &sources, &[]);
        assert!(chat.contains("[2]") || chat.contains("[1]"));
    }

    #[test]
    fn fallback_ignores_listing_junk_and_leads_with_definition() {
        let sources = vec![
            src(1, "apps.apple.com", "‎Apps for iPhone - App Store", "Today for iPhone App Store games apps charts cases and more"),
            src(2, "fa.wikipedia.org", "جاوااسکریپت - ویکی‌پدیا", "جاوااسکریپت یک زبان برنامه‌نویسی پویا است که در مرورگرها اجرا می‌شود. جاوااسکریپت توسط برندان ایچ در سال ۱۹۹۵ ساخته شد."),
        ];
        let md = AiAgent::fallback_overview("جاوا اسکریپت چیست", &sources, "فناوری");
        assert!(!md.contains("Apps for iPhone"), "{md}");
        assert!(md.contains("زبان برنامه‌نویسی"), "{md}");
        assert!(md.contains("[2]"), "{md}");
    }

    #[test]
    fn fallback_rejects_incidental_definition_mentions() {
        // A page about another subject that happens to mention the queried
        // term in its body is not a definition of it.
        let sources = vec![
            src(
                1,
                "fa.wikipedia.org",
                "ایکس‌باکس گیم استودیوز - ویکی‌پدیا",
                "ماینکرفت نینجا تئوری و آبسیدین زیرمجموعه‌های این استودیو هستند و در سال ۲۰۱۸ خریداری شدند",
            ),
            src(
                2,
                "fa.wikipedia.org",
                "تاریخچه یوتیوب - ویکی‌پدیا",
                "یوتیوب توسط چاد هرلی و استیو چن ساخته شد و بعدها ویدیوهای ماینکرفت در آن محبوب شد",
            ),
        ];
        let md = AiAgent::fallback_overview("ماینکرفت چیست", &sources, "");
        assert!(md.contains("پاسخ مطمئنی پیدا نکرد"), "{md}");
        assert!(!md.contains("پاسخ مستقیم"), "{md}");
    }

    #[test]
    fn fallback_prefers_definition_lead_over_continuation_mention() {
        let sources = vec![
            src(
                1,
                "fa.wikipedia.org",
                "پایتون (زبان برنامه‌نویسی) - ویکی‌پدیا",
                "پایتون یک زبان برنامه‌نویسی چندپارادایمی است که برای آموزش برنامه‌نویسی استفاده می‌شود",
            ),
            src(
                3,
                "digiato.com",
                "آنتروپیک زبان برنامه‌نویسی جدید منتشر کرد",
                "همچنین یک شبیه‌ساز رسمی از پردازنده‌ها ساخته شده که می‌تواند برنامه‌هایی مثل پایتون و جاوا را اجرا کند",
            ),
        ];
        let md = AiAgent::fallback_overview("آموزش پایتون", &sources, "فناوری");
        let first_para = md.lines().find(|l| !l.trim().is_empty() && !l.starts_with("پاسخ")).unwrap_or("");
        assert!(first_para.contains("زبان برنامه‌نویسی"), "{md}");
        assert!(!first_para.contains("شبیه‌ساز"), "{md}");
    }

    #[test]
    fn fallback_prefers_top_source_for_one_word_navigational_query() {
        let sources = vec![
            src(
                1,
                "cafebazaar.ir",
                "دانلود برنامه و بازی برای اندروید | بازار",
                "بازار، بزرگ‌ترین استور فارسی‌زبان و کامل‌ترین مرجع بازی‌ها و برنامه‌های اندروید در ایران است",
            ),
            src(
                2,
                "fa.wikipedia.org",
                "نت‌بازار Chrome - ویکی‌پدیا",
                "بازار Chrome ، کروم وب استور یک فروشگاه اینترنتی برنامه‌های کاربردی وب گوگل است",
            ),
        ];
        let md = AiAgent::fallback_overview("بازار", &sources, "");
        assert!(md.contains("استور"), "{md}");
        assert!(!md.contains("کروم وب استور"), "{md}");
    }

    #[test]
    fn fallback_treats_intent_words_as_non_subject_terms() {
        // «آموزش» is an intent word: a Python article still answers the query,
        // so the gate must not demand that its title contain «آموزش».
        let sources = vec![src(
            1,
            "fa.wikipedia.org",
            "پایتون (زبان برنامه‌نویسی) - ویکی‌پدیا",
            "پایتون یک زبان برنامه‌نویسی چندپارادایمی است که برای آموزش و شروع برنامه‌نویسی بسیار مناسب است",
        )];
        let md = AiAgent::fallback_overview("آموزش پایتون", &sources, "فناوری");
        assert!(!md.contains("پاسخ مطمئنی پیدا نکرد"), "{md}");
        assert!(md.contains("زبان برنامه‌نویسی"), "{md}");
    }

    #[test]
    fn prompts_instruct_direct_grounded_answer() {
        let agent = AiAgent::new(AiConfig::default());
        let sources = vec![src(1, "fa.wikipedia.org", "هوش مصنوعی", "هوش مصنوعی شاخه‌ای از علوم رایانه است")];
        let msgs = agent.overview_messages("هوش مصنوعی چیست", &sources, "فناوری", "fa");
        let sys = msgs[0]["content"].as_str().unwrap().to_lowercase();
        assert!(sys.contains("direct") && sys.contains("question"), "{sys}");
        let chat = agent.chat_messages("ادامه بده", &sources, &[], "فناوری", "fa");
        let csys = chat[0]["content"].as_str().unwrap().to_lowercase();
        assert!(csys.contains("tool") && csys.contains("memory"), "{csys}");
    }

    #[test]
    fn stream_chunk_parser_handles_openai_sse() {
        assert_eq!(
            AiAgent::parse_stream_chunk(r#"{"choices":[{"delta":{"content":"سلام"}}]}"#),
            Some("سلام".into())
        );
        assert_eq!(AiAgent::parse_stream_chunk("[DONE]"), None);
        assert_eq!(AiAgent::parse_stream_chunk(r#"{"choices":[{"delta":{}}]}"#), None);
        assert_eq!(AiAgent::parse_stream_chunk("not json"), None);
    }

    #[test]
    fn followups_are_localized() {
        let fa = AiAgent::followups("هوش مصنوعی", "فناوری");
        assert!(fa.iter().any(|s| s.contains("چیست")));
        assert!(fa.iter().any(|s| s.contains("فناوری")));
        let en = AiAgent::followups("quantum computing", "");
        assert!(en.iter().any(|s| s.starts_with("What is")));
    }

    #[test]
    fn soul_and_search_tool_are_wired_into_prompts() {
        let agent = AiAgent::new(AiConfig::default());
        assert!(SOUL.contains("search_begard"));
        assert!(SOUL.contains("web_fetch"));
        assert!(SOUL.contains("private"));
        assert!(SOUL.contains("agent"));
        assert!(SOUL.contains("top_k"));
        assert!(SOUL.contains("own knowledge"));
        assert!(SOUL.contains("optional"));
        assert!(SOUL.contains("Ignore"));
        let tool = agent.search_tool();
        assert_eq!(tool["function"]["name"].as_str(), Some("search_begard"));
        assert!(tool["function"]["parameters"]["properties"]["top_k"].is_object());
        let required = tool["function"]["parameters"]["required"].as_array().unwrap();
        assert!(required.iter().any(|v| v == "top_k"));
        let web = agent.web_fetch_tool();
        assert_eq!(web["function"]["name"].as_str(), Some("web_fetch"));
        assert!(web["function"]["parameters"]["properties"]["urls"].is_object());
        assert!(web["function"]["parameters"]["properties"]["url"].is_object());
        assert_eq!(agent.tools().len(), 2);
        let mut no_fetch = AiConfig::default();
        no_fetch.web_fetch = false;
        assert_eq!(AiAgent::new(no_fetch).tools().len(), 1);
        let msgs = agent.tool_messages(AnswerMode::Overview, "پایتون چیست؟", &[], "فناوری", "fa");
        let sys = msgs[0]["content"].as_str().unwrap();
        assert!(sys.contains("search_begard"));
        assert!(sys.contains("Begard AI"));
        assert!(sys.contains("review SOUL.md"));
        let user = msgs[1]["content"].as_str().unwrap();
        assert!(user.contains("First review SOUL.md"));
        assert!(user.contains("top_k"));
        let sources = vec![src(1, "fa.wikipedia.org", "پایتون", "پایتون یک زبان برنامه‌نویسی است.")];
        let tool_text = AiAgent::format_tool_results(&sources);
        assert!(tool_text.contains("[1] پایتون"));
        assert!(tool_text.contains("fa.wikipedia.org"));
        assert!(tool_text.contains("Optional search results"));
        assert!(tool_text.contains("own knowledge"));
        assert!(tool_text.contains("ignore"));
        let empty = AiAgent::format_tool_results(&[]);
        assert!(empty.contains("No indexed results"));
    }

    #[test]
    fn weak_search_fallback_explains_in_at_least_15_lines() {
        let weak = AiAgent::fallback_overview("موضوع ناموجود", &[], "");
        assert!(weak.contains("راهنمایی عمومی"));
        assert!(weak.lines().count() >= 15, "{}", weak.lines().count());
        // Off-topic results also trigger the explanation path and list what
        // was inspected with citation markers.
        let off = vec![src(1, "a.ir", "عنوان نامرتبط", "متن کاملاً بی‌ربط دربارهٔ آشپزی")];
        let weak2 = AiAgent::fallback_overview("موضوع ناموجود", &off, "");
        assert!(weak2.contains("راهنمایی عمومی"));
        assert!(weak2.lines().count() >= 15);
        assert!(weak2.contains("[1]"));
        let en = AiAgent::fallback_chat("nonexistent topic", &[], &[]);
        assert!(en.contains("General guidance"));
        assert!(en.lines().count() >= 15);
    }

    #[tokio::test]
    async fn disabled_agent_streams_fallback_events() {
        let mut cfg = AiConfig::default();
        cfg.enabled = false;
        cfg.stream_delay_ms = 0;
        let agent = AiAgent::new(cfg);
        let (tx, mut rx) = mpsc::channel(256);
        let sources = vec![src(1, "a.ir", "عنوان اول", "توضیح اول")];
        let res = agent
            .generate(
                AnswerMode::Overview,
                "موضوع تست",
                sources,
                &[],
                "فناوری",
                "fa",
                None,
                tx,
            )
            .await;
        assert!(!res.used_llm);
        assert!(res.text.contains("[1]"));
        let mut saw_sources = false;
        let mut deltas = String::new();
        while let Ok(ev) = rx.try_recv() {
            match ev {
                AiEvent::Sources { sources } => saw_sources = !sources.is_empty(),
                AiEvent::Delta { text } => deltas.push_str(&text),
                _ => {}
            }
        }
        assert!(saw_sources);
        assert_eq!(deltas, res.text);
        assert!(res.error.as_deref().unwrap_or("").contains("disabled"));
    }

    #[tokio::test]
    async fn web_fetch_tool_is_optional_and_injectable() {
        let cfg = AiConfig::default();
        let mock: FetchFn = Arc::new(|url: String| {
            Box::pin(async move {
                Ok(AiSource {
                    index: 0,
                    title: "Page title".into(),
                    url,
                    domain: "news.example".into(),
                    snippet: "دقیق‌ترین جزئیات خبر".into(),
                    ..Default::default()
                })
            })
        });
        let agent = AiAgent::new(cfg.clone()).with_fetch(mock);
        let page = agent
            .execute_web_fetch("https://news.example/story", "خبر")
            .await
            .unwrap();
        assert_eq!(page.domain, "news.example");
        assert!(page.snippet.contains("جزئیات"));
        // Private/local hosts are rejected before any callback runs.
        assert!(agent.execute_web_fetch("http://127.0.0.1:5000/", "x").await.is_err());
        assert!(agent.execute_web_fetch("http://localhost/", "x").await.is_err());
        assert!(agent.execute_web_fetch("file:///etc/passwd", "x").await.is_err());
        // Disabled config also rejects direct fetches when no override is set.
        let mut off_cfg = AiConfig::default();
        off_cfg.web_fetch = false;
        let off = AiAgent::new(off_cfg);
        assert!(off.execute_web_fetch("https://example.com/", "x").await.is_err());
    }
}
