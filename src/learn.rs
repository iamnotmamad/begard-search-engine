//! Automatic word learning: vocabulary statistics (document/collection
//! frequency) and a corpus-driven semantic association network.
//!
//! This is a dependency-free distributional learner:
//! - every crawled document teaches the vocabulary its tokens and counts;
//! - terms that repeatedly co-occur across *different* sites (with extra
//!   weight when both appear in title/meta/headings) become associated;
//! - weights combine normalised PMI, geometric conditional probability and
//!   support shrinkage, so both rare accidental pairs and single-site
//!   boilerplate ("خرید → دیجیاتو" because one site has 85 pages) stay weak;
//! - large sites are attenuated by `1 / sqrt(pages_on_domain)`, and
//!   multilingual function words are filtered out of the graph;
//! - the index uses learned edges as low-weight query expansions, and the
//!   store persists them in SQLite so the lexicon grows with every crawl.
//!
//! It complements (does not replace) the curated synonym table: learned
//! edges are soft scoring signals and never satisfy hard subject coverage.

use crate::index::Doc;
use crate::tokenizer::{is_stopword, tokenize_joined};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// One directed learned association (persisted in SQLite `term_edges`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LearnedEdge {
    pub term: String,
    pub related: String,
    /// 0..1 association weight.
    pub weight: f64,
    /// Number of documents in which both terms occur.
    pub cooc: u32,
    /// "learned" (or future kinds such as "morph").
    pub kind: String,
}

#[derive(Debug, Clone, Default)]
pub struct LearnModel {
    /// token -> (document frequency, collection frequency)
    pub vocab: HashMap<String, (u32, u32)>,
    /// token -> top related tokens sorted by weight desc
    pub edges: HashMap<String, Vec<(String, f64)>>,
    /// Flat directed edge list for persistence/API output.
    pub edge_list: Vec<LearnedEdge>,
}

impl LearnModel {
    pub fn vocab_len(&self) -> usize {
        self.vocab.len()
    }
    pub fn edge_count(&self) -> usize {
        self.edge_list.len()
    }
    pub fn related(&self, term: &str) -> Vec<LearnedEdge> {
        self.edge_list
            .iter()
            .filter(|e| e.term == term)
            .cloned()
            .collect()
    }
}

/// Extra function words / boilerplate tokens that must never become
/// association-graph nodes. The crawler visits multilingual sites (Persian,
/// English, Danish, Swedish, German, Dutch, Spanish, Portuguese, French,
/// Italian, Balkan languages …) and `tokenize` only knows a small
/// Persian/English stopword list; without this filter foreign function words
/// ("af", "det", "som", "artikel", "como", "sobre", "arhiva", "glavna" …)
/// used to flood the learned network with junk edges.
fn is_noise_token(t: &str) -> bool {
    if is_stopword(t) {
        return true;
    }
    static NOISE_SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    const NOISE: &[&str] = &[
        // English
        "and", "for", "with", "from", "that", "this", "these", "those", "was", "were",
        "been", "being", "have", "has", "had", "will", "would", "could", "should", "not",
        "but", "you", "your", "they", "their", "there", "here", "which", "who", "whom",
        "when", "where", "why", "also", "into", "than", "then", "more", "most", "some",
        "any", "all", "each", "other", "such", "only", "just", "like", "over", "under",
        "about", "after", "before", "between", "through", "during", "without", "within",
        "against", "because", "while", "however", "article", "articles", "page", "pages",
        "home", "menu", "contact", "login", "register", "search", "read", "click",
        "cookie", "cookies", "privacy", "policy", "terms", "copyright", "rights", "reserved",
        "right", "reserv", "all", "filter", "sort", "price", "cart", "checkout",
        // Danish / Norwegian
        "af", "det", "den", "som", "med", "efter", "til", "og", "at", "på", "for", "fra",
        "har", "kan", "man", "var", "hvor", "hvad", "ikke", "dette", "disse", "en", "et",
        "er", "blev", "bliver", "skal", "skulle", "vil", "ville", "kunne", "må", "meget",
        "mere", "mest", "også", "bare", "da", "når", "hvordan", "hvorfor", "alle", "andre",
        "anden", "andet", "her", "der", "nu", "altid", "aldrig", "igen", "uden", "gennem",
        "mellem", "hos", "ved", "bag", "samt", "både", "enten", "hverken", "men", "eller",
        "fordi", "derfor", "så", "artikel", "artikler", "artikelen", "side", "sider", "hjem",
        "kontakt", "søg", "læs", "seneste", "nyheder", "følg", "dagen",
        // Swedish
        "av", "att", "och", "är", "för", "ett", "inte", "till", "från", "vad", "hur",
        "varför", "mer", "också", "bara", "när", "här", "där", "alltid", "all", "aldrig",
        "igen", "utan", "mellan", "vid", "över", "eftersom", "därför", "artiklar", "sida",
        "sidor", "hem", "sök", "läs", "senaste", "nyheter",
        // German
        "der", "die", "das", "dem", "des", "ein", "eine", "einen", "einem", "einer",
        "und", "oder", "aber", "mit", "von", "zu", "zum", "zur", "im", "in", "am", "an",
        "auf", "aus", "bei", "nach", "über", "unter", "zwischen", "durch", "gegen", "ohne",
        "um", "ist", "sind", "war", "waren", "wird", "werden", "wurde", "wurden", "hat",
        "haben", "hatte", "hatten", "kann", "können", "konnte", "muss", "müssen", "soll",
        "sollen", "will", "wollen", "nicht", "auch", "sich", "als", "so", "wie", "wenn",
        "dass", "dann", "noch", "nur", "schon", "sehr", "mehr", "viele", "alle", "andere",
        "anderer", "anderes", "seite", "seiten", "startseite", "suche", "lesen", "neueste",
        "nachrichten",
        // Dutch
        "het", "een", "van", "op", "te", "dat", "deze", "voor", "aan", "om", "ook", "als",
        "dan", "nog", "wel", "geen", "maar", "door", "naar", "uit", "bij", "tot", "want",
        "dus", "of", "zich", "haar", "hun", "zijn", "wordt", "worden", "werd", "werden",
        "heeft", "hebben", "had", "hadden", "zal", "zullen", "zou", "zouden", "kon", "konden",
        "moet", "moeten", "moest", "moesten", "mag", "mogen", "mocht", "mochten", "wil",
        "willen", "wilde", "wilden", "zoals", "pagina", "zoeken", "lezen", "nieuwste",
        "nieuws",
        // Spanish / Portuguese
        "como", "sobre", "para", "por", "uma", "dos", "das", "os", "as", "de", "la", "el",
        "en", "y", "lo", "que", "es", "son", "fue", "ser", "estar", "con", "sin", "pero",
        "más", "mas", "muy", "también", "tambien", "cuando", "donde", "este", "esta", "estos",
        "estas", "ese", "esa", "artículo", "artigo", "artículos", "artigos", "página",
        "inicio", "contacto", "buscar", "leer", "noticias", "últimas", "ultimas",
        // French / Italian
        "le", "les", "un", "une", "du", "au", "aux", "et", "est", "sont", "été", "avec",
        "sans", "mais", "par", "sur", "dans", "plus", "très", "aussi", "quand", "où",
        "cette", "ces", "accueil", "recherche", "lire", "actualités", "dernières", "il",
        "di", "che", "per", "non", "una", "uno", "sono", "era", "essere", "avere", "anche",
        "più", "molto", "questo", "questa", "questi", "queste", "articolo", "articoli",
        "cerca", "leggi", "notizie",
        // Balkan / Slavic function words & boilerplate
        "je", "su", "na", "za", "od", "do", "po", "iz", "sa", "se", "ne", "da", "li",
        "kao", "koji", "koja", "koje", "bio", "bila", "bilo", "biti", "ima", "imaju",
        "sve", "ali", "ili", "ako", "kada", "gde", "gdje", "ovaj", "ova", "ovo", "taj",
        "ta", "to", "još", "jos", "već", "vec", "samo", "vrlo", "više", "vise", "arhiva",
        "glavna", "stranica", "članak", "clanak", "članci", "clanci", "kategorija",
        // Arabic function words
        "في", "من", "على", "إلى", "الى", "عن", "هذا", "هذه", "ذلك", "تلك", "التي", "الذي",
        "الذين", "كان", "كانت", "كانوا", "يكون", "تكون", "مع", "قد", "لا", "ما", "أن", "ان",
        "إن", "او", "أو", "ثم", "حتى", "بين", "بعد", "قبل", "كل", "بعض", "غير", "عند", "حيث",
        "كما", "لم", "لن", "له", "لها", "لهم", "به", "بها", "فيه", "فيها", "منه", "منها",
        "عليه", "عليها", "إليه", "اليها", "نحن", "هم", "هو", "هي", "أنت", "انا", "أنا",
        "نعم", "ليس", "ليست", "أي", "اي", "أين", "اين", "كيف", "متى", "لماذا", "ماذا",
        // Indonesian / Malay function words
        "dan", "yang", "di", "ke", "dari", "untuk", "dengan", "pada", "adalah", "ini", "itu",
        "tidak", "dalam", "akan", "bisa", "oleh", "sebagai", "juga", "atau", "karena", "sudah",
        "belum", "lebih", "sangat", "hanya", "para", "kami", "kita", "mereka", "saya", "anda",
        "dia", "apa", "siapa", "mana", "kapan", "mengapa", "bagaimana", "sebuah", "suatu",
        "secara", "serta", "agar", "supaya", "jika", "kalau", "maka", "sehingga", "tetapi",
        "namun", "sedangkan", "terhadap", "melalui", "antara", "tanpa", "hingga", "sampai",
        "sejak", "selama", "semua", "setiap", "beberapa", "banyak", "sedikit", "lain", "lainnya",
        "sendiri", "sama", "baru", "lama", "besar", "kecil", "tinggi", "rendah", "baik", "buruk",
        "benar", "salah", "mudah", "sulit", "penting", "umum", "khusus", "resmi", "utama",
        "pertama", "kedua", "terakhir", "berikut", "sebelumnya", "kemudian", "sekarang",
        // Turkish function words
        "ve", "bir", "bu", "şu", "şu", "için", "ile", "olarak", "olan", "var", "yok", "ama",
        "fakat", "ancak", "gibi", "kadar", "sonra", "önce", "daha", "en", "çok", "az", "her",
        "hiç", "bazı", "tüm", "bütün", "kendi", "biz", "siz", "onlar", "ben", "sen", "ne",
        "nasıl", "neden", "niçin", "nerede", "kim", "hangi", "zaman", "eğer", "çünkü", "ise",
        "ya", "veya", "hem", "değil", "oldu", "olduğu", "olmak", "etmek", "yapmak", "göre",
        "karşı", "üzere", "arasında", "içinde", "dışında", "hakkında",
        // Russian function words
        "и", "в", "во", "не", "что", "он", "я", "с", "со", "как", "а", "то", "все", "она",
        "так", "его", "но", "да", "ты", "к", "у", "же", "вы", "за", "бы", "по", "только",
        "ее", "мне", "было", "вот", "от", "меня", "еще", "нет", "о", "из", "ему", "теперь",
        "когда", "даже", "ну", "вдруг", "ли", "если", "уже", "или", "ни", "быть", "был",
        "него", "до", "вас", "опять", "уж", "вам", "ведь", "там", "потом", "себя", "ничего",
        "ей", "может", "они", "тут", "где", "есть", "надо", "ней", "для", "мы", "тебя", "их",
        "чем", "была", "сам", "чтоб", "без", "будто", "чего", "раз", "тоже", "себе", "под",
        "будет", "тогда", "кто", "этот", "того", "потому", "этого", "какой", "совсем", "ним",
        "здесь", "этом", "один", "почти", "мой", "тем", "чтобы", "нее", "были", "куда",
        "зачем", "всех", "никогда", "можно", "при", "наконец", "два", "об", "другой", "хоть",
        "после", "над", "больше", "тот", "через", "эти", "нас", "про", "всего", "них", "какая",
        "много", "разве", "три", "эту", "моя", "впрочем", "хорошо", "свою", "этой", "перед",
        "иногда", "лучше", "чуть", "том", "нельзя", "такой", "им", "более", "всегда",
        "конечно", "всю", "между",
        // Ukrainian / Belarusian function words (Wikipedia chrome)
        "на", "та", "що", "як", "це", "до", "з", "у", "від", "для", "про", "але", "або",
        "якщо", "коли", "де", "хто", "який", "яка", "яке", "які", "його", "її", "їх", "ми",
        "ви", "вони", "він", "вона", "був", "була", "було", "бути", "є", "немає", "так", "ні",
        "вже", "ще", "тільки", "також", "дуже", "більше", "менше", "після", "перед", "через",
        "між", "під", "над", "біля", "серед", "інші", "інший", "кожен", "кожна", "всі", "саме",
        "може", "можуть", "треба", "потрібно",
        // Extra Danish/Swedish/Balkan web nouns seen in Wikipedia chrome
        "arkiv", "dag", "dobro", "erobrede", "grænse", "grænsen", "jeziku", "purpos", "exampl",
        // Persian web chrome / generic page furniture (never a topic)
        "صفحه", "اصلی", "خانه", "تماس", "درباره", "ورود", "ثبت", "نام", "بیشتر", "بخوانید",
        "ادامه", "مطلب", "مطالب", "اشتراک", "گذاری", "نظر", "دیدگاه", "جستجو", "جستجوی",
        "منو", "فهرست", "لینک", "لینکها", "کلیک", "اینجا", "کلیه", "حقوق", "محفوظ",
        "استفاده", "سیاست", "حریم", "خصوصی", "قوانین", "وبسایت", "سایت", "صفحات", "خوش",
        "آمدید", "بازگشت", "بالا", "پایین", "قبلی", "بعدی", "اول", "آخر", "آخرین", "جدید",
        "جدیدترین", "پربازدید", "پربازدیدترین", "پیشنهاد", "ویژه", "همه", "دیگر", "بخش",
        "بخشها", "خدمات", "اطلاعات", "ارتباط", "ما", "شوید", "کنید", "شما", "خود",
        "می", "ها", "های", "هایی", "ترین", "تر",
        "هستید", "هستند", "نیست", "حال", "مورد", "طور", "صورت", "جهت", "خصوص",
        "حاضر", "لطفا", "لطفاً", "بسیار", "خیلی", "توان", "توانید", "تواند",
        "توانند", "کنیم", "کنند", "کرد", "کرده", "دارد", "دارند", "باشد",
        "باشند", "بود", "بودن", "شوند", "شدن", "شده", "شد", "ای", "ام", "ات",
        "اش", "آنها", "آنان", "ایشان", "خودش", "خودم", "خودتان", "دیگری",
        "دیگران", "چند", "ده", "داد", "دهد", "دهند", "میدهد", "میدهند",
        "دهیم", "دهم", "دهید", "کردیم", "کردند", "شدیم", "شدند", "باشیم",
        "باشید", "هستم", "هستی", "نیستم", "نیستند",
        "دهندگان", "کنندگان", "گیرندگان", "شوندگان",
        "فراموش", "بازیابی", "پذیرم", "میپذیرم", "میپذیرید", "بسپار", "بسپارید",
        "مرا", "ریزی", "انصراف", "ویجت", "نشانی", "رمزعبور",
    ];
    NOISE_SET.get_or_init(|| NOISE.iter().copied().collect()).contains(t)
}

/// Collapse hosts to their registrable site (eTLD+1-ish) for association
/// statistics: `en.wikipedia.org` / `fa.wikipedia.org` → `wikipedia.org`,
/// `blog.faradars.org` → `faradars.org`, `portal.ac.ir` → `portal.ac.ir`.
/// Without this, every subdomain counted as an independent domain, letting
/// one site's MediaWiki language selector (70+ `*.wikipedia.org` mirrors) and
/// its own `blog.`/`shop.` pages manufacture cross-domain odds.
fn canon_learn_domain(d: &str) -> String {
    let h = d.trim().trim_end_matches('.').trim_start_matches("www.").to_lowercase();
    if h.is_empty() || h.parse::<std::net::IpAddr>().is_ok() {
        return h;
    }
    // Wikimedia projects share MediaWiki's language selector boilerplate
    // across wikipedia/wikidata/wikisource/...; treat them as one editorial
    // site for association support. Check before the label-count guard
    // because bare wikipedia.org / wikisource.org / wikidata.org are 2 labels.
    const WIKIMEDIA: &[&str] = &[
        "wikipedia.org",
        "wikidata.org",
        "wikisource.org",
        "wikimedia.org",
        "wiktionary.org",
        "wikibooks.org",
        "wikiquote.org",
        "wikinews.org",
        "wikiversity.org",
        "wikivoyage.org",
        "mediawiki.org",
    ];
    if WIKIMEDIA.iter().any(|suffix| h == *suffix || h.ends_with(&format!(".{suffix}"))) {
        return "wikimedia.org".to_string();
    }
    let parts: Vec<&str> = h.split('.').collect();
    if parts.len() < 3 {
        return h;
    }
    if parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) {
        return h;
    }
    const TWO_LEVEL: &[&str] = &[
        "ac.ir", "gov.ir", "org.ir", "co.ir", "id.ir", "sch.ir", "msrt.ir", "ac.uk", "co.uk",
        "org.uk", "gov.uk", "com.au", "net.au", "org.au", "co.jp", "ne.jp", "or.jp", "com.br",
        "com.cn", "com.tr", "co.in", "co.nz", "co.za", "com.my", "com.sg", "com.pk", "com.ua",
        "com.ru", "org.ru", "net.ru", "com.eg", "com.sa", "com.qa", "co.id", "ac.id", "or.id",
        "go.id", "web.id", "com.hk", "com.tw", "com.ar", "com.mx", "com.co", "com.pe", "com.ve",
        "com.ng", "co.ke", "co.il", "org.il", "ac.il", "gov.il", "com.ph", "com.vn", "com.bd",
        "com.np", "com.lk",
    ];
    let last2 = format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1]);
    if TWO_LEVEL.contains(&last2.as_str()) {
        if parts.len() >= 4 {
            return parts[parts.len() - 3..].join(".");
        }
        return h;
    }
    last2
}

/// A token must pass length/noise/number filters to enter the network.
fn eligible_term(t: &str) -> bool {
    let clen = t.chars().count();
    clen >= 2
        && !(clen < 3 && t.is_ascii())
        && !is_noise_token(t)
        && !t.chars().all(|c| c.is_ascii_digit())
}

fn pair_key(a: u32, b: u32) -> u64 {
    if a < b {
        ((a as u64) << 32) | b as u64
    } else {
        ((b as u64) << 32) | a as u64
    }
}

/// Learn vocabulary + co-occurrence associations from the whole corpus.
///
/// Algorithm (v3, windowed co-occurrence + PMI + domain-deduplicated support):
/// 1. Weight each document by `1 / sqrt(pages_on_its_domain)` so a large site
///    (85 pages) cannot outvote the rest of the corpus and form fake
///    associations like `خرید → دیجیاتو`.
/// 2. Primary fields (title/meta/headings) co-occur across the whole small
///    field set (up to 120 terms); body co-occurrence is measured inside
///    sliding windows of 12 tokens (step 6), never across a whole 100 KB
///    page. This keeps associations local/topical and lets every term
///    participate instead of truncating long pages by alphabetical rank.
/// 3. Stopwords, multilingual function words, Persian/EU web chrome and pure
///    numbers are filtered out; ZWNJ compounds use their joined form only
///    (`حمل‌ونقل` → `حملونقل`, never the bound fragment `ونقل`).
/// 4. Require cross-domain support (`domains >= 2`, `docs >= 2`) then score
///    normalized PMI × geometric conditional probability × support shrinkage,
///    with a small primary-field bonus and a specificity penalty for very
///    high-df hub words. Edges below 0.10 are dropped; each term keeps its
///    top 6 strongest associations.
/// Deterministic order (terms sorted) so persisted output is stable.
pub fn learn_from_docs(docs: &[Doc]) -> LearnModel {
    #[derive(Default, Clone, Copy)]
    struct PairStat {
        docs: u32,
        eff: f64,
        domains: u32,
        last_domain: u32,
        primary_both: u32,
    }

    let mut vocab: HashMap<String, (u32, u32)> = HashMap::new();

    // Domain page counts drive the sublinear document weight.
    let mut domain_counts: HashMap<String, usize> = HashMap::new();
    for doc in docs {
        *domain_counts.entry(canon_learn_domain(&doc.domain)).or_insert(0) += 1;
    }

    // Process documents grouped by domain so a single running "last domain"
    // per pair yields the distinct-domain support count cheaply.
    let mut order: Vec<&Doc> = docs.iter().collect();
    order.sort_by(|a, b| {
        canon_learn_domain(&a.domain)
            .cmp(&canon_learn_domain(&b.domain))
            .then_with(|| a.url.cmp(&b.url))
    });

    let mut term_ids: HashMap<String, u32> = HashMap::new();
    let mut id_terms: Vec<String> = Vec::new();
    let mut eff_df: Vec<f64> = Vec::new();
    let mut domain_ids: HashMap<String, u32> = HashMap::new();
    let mut pairs: HashMap<u64, PairStat> = HashMap::new();
    let mut total_eff = 0.0f64;

    fn id_of(
        t: &str,
        term_ids: &mut HashMap<String, u32>,
        id_terms: &mut Vec<String>,
        eff_df: &mut Vec<f64>,
    ) -> u32 {
        if let Some(&id) = term_ids.get(t) {
            return id;
        }
        let id = id_terms.len() as u32;
        term_ids.insert(t.to_string(), id);
        id_terms.push(t.to_string());
        eff_df.push(0.0);
        id
    }

    const BODY_WINDOW: usize = 12;
    const BODY_STEP: usize = 6;
    const PRIMARY_CAP: usize = 120;

    for doc in order {
        let dom = canon_learn_domain(&doc.domain);
        let dom_id = {
            let next = domain_ids.len() as u32;
            *domain_ids.entry(dom.clone()).or_insert(next)
        };
        let doc_w = 1.0 / (domain_counts.get(&dom).copied().unwrap_or(1) as f64).sqrt();
        total_eff += doc_w;

        let title_t = tokenize_joined(&doc.title);
        let meta_t = tokenize_joined(&doc.meta_desc);
        let head_t = tokenize_joined(&doc.headings);
        // Bound the body used for association learning: long article bodies
        // produced huge pair maps and dominated every crawl-tick rebuild,
        // while the first few thousand characters carry the topic signal.
        let body_src: String = doc.body.chars().take(2500).collect();
        let body_t = tokenize_joined(&body_src);

        // 1) Raw vocabulary stats (API vocabulary df/cf) + effective weighted
        //    df for the association PMI denominator.
        let mut doc_terms: HashSet<&String> = HashSet::new();
        for t in title_t.iter().chain(meta_t.iter()).chain(head_t.iter()).chain(body_t.iter()) {
            doc_terms.insert(t);
            let e = vocab.entry(t.clone()).or_insert((0, 0));
            e.1 += 1;
        }
        let mut doc_terms_sorted: Vec<&String> = doc_terms.into_iter().collect();
        doc_terms_sorted.sort();
        for t in doc_terms_sorted {
            if let Some(e) = vocab.get_mut(t) {
                e.0 += 1;
            }
            if !eligible_term(t) {
                continue;
            }
            let id = id_of(t, &mut term_ids, &mut id_terms, &mut eff_df);
            eff_df[id as usize] += doc_w;
        }

        // 2) Pair collection for this document. Primary-field pairs are
        //    collected across the whole title/meta/headings; body pairs only
        //    within sliding windows so distant boilerplate never links.
        let mut doc_pairs: HashMap<u64, bool> = HashMap::new();

        let mut primary_seen: HashSet<u32> = HashSet::new();
        let mut primary_ids: Vec<u32> = Vec::new();
        for t in title_t.iter().chain(meta_t.iter()).chain(head_t.iter()) {
            if !eligible_term(t) {
                continue;
            }
            let Some(&id) = term_ids.get(t) else { continue };
            if primary_seen.insert(id) {
                primary_ids.push(id);
                if primary_ids.len() >= PRIMARY_CAP {
                    break;
                }
            }
        }
        for i in 0..primary_ids.len() {
            for j in (i + 1)..primary_ids.len() {
                doc_pairs.insert(pair_key(primary_ids[i], primary_ids[j]), true);
            }
        }

        let body_ids: Vec<u32> = body_t
            .iter()
            .filter(|t| eligible_term(t))
            .filter_map(|t| term_ids.get(t).copied())
            .collect();
        let mut start = 0usize;
        while start < body_ids.len() {
            let end = (start + BODY_WINDOW).min(body_ids.len());
            if end - start >= 2 {
                let mut uniq: Vec<u32> = Vec::with_capacity(BODY_WINDOW);
                for &id in &body_ids[start..end] {
                    if !uniq.contains(&id) {
                        uniq.push(id);
                    }
                }
                for i in 0..uniq.len() {
                    for j in (i + 1)..uniq.len() {
                        doc_pairs
                            .entry(pair_key(uniq[i], uniq[j]))
                            .or_insert(false);
                    }
                }
            }
            if end == body_ids.len() {
                break;
            }
            start += BODY_STEP;
        }

        // 3) Accumulate into cross-document pair statistics.
        for (key, is_primary) in doc_pairs {
            let st = pairs.entry(key).or_default();
            st.docs += 1;
            st.eff += doc_w;
            if is_primary {
                st.primary_both += 1;
            }
            if st.domains == 0 {
                st.domains = 1;
                st.last_domain = dom_id;
            } else if st.last_domain != dom_id {
                st.domains += 1;
                st.last_domain = dom_id;
            }
        }
    }

    // 4) Score the network: normalized PMI × conditional affinity × support
    //    shrinkage × specificity, with a small primary-field bonus.
    let n_docs = docs.len().max(1) as f64;
    let mut per_term: HashMap<u32, Vec<(u32, f64, u32)>> = HashMap::new();
    for (key, st) in pairs {
        if st.domains < 2 || st.docs < 2 {
            continue;
        }
        let ia = (key >> 32) as u32;
        let ib = (key & 0xffff_ffff) as u32;
        let dfa = eff_df.get(ia as usize).copied().unwrap_or(0.0).max(1e-6);
        let dfb = eff_df.get(ib as usize).copied().unwrap_or(0.0).max(1e-6);
        let co = st.eff;
        if co < 1.0 {
            continue;
        }
        // PMI is clamped at zero: complete co-occurrence on a tiny corpus
        // (where one term appears in every document) still gets a strong
        // edge from conditional affinity below instead of being discarded.
        let pmi = ((co * total_eff) / (dfa * dfb)).max(1.0).ln();
        let p_ab = (co / dfa).min(1.0);
        let p_ba = (co / dfb).min(1.0);
        let assoc = (p_ab * p_ba).sqrt();
        let pmi_n = (pmi / 3.0).min(1.0);
        let support = (co / (co + 4.0)) * (st.docs as f64 / (st.docs as f64 + 2.0));
        let primary_bonus = 0.18 * (st.primary_both as f64 / st.docs.max(1) as f64);
        let raw_dfa = id_terms
            .get(ia as usize)
            .and_then(|t| vocab.get(t))
            .map(|v| v.0 as f64)
            .unwrap_or(0.0);
        let raw_dfb = id_terms
            .get(ib as usize)
            .and_then(|t| vocab.get(t))
            .map(|v| v.0 as f64)
            .unwrap_or(0.0);
        let generic = (raw_dfa.max(raw_dfb) / n_docs).min(1.0);
        let specificity = 1.0 / (1.0 + 0.7 * generic);
        let weight = ((0.55 * pmi_n + 0.45 * assoc + primary_bonus)
            * support
            * specificity
            * 1.22)
            .clamp(0.0, 0.95);
        if weight < 0.10 {
            continue;
        }
        per_term.entry(ia).or_default().push((ib, weight, st.docs));
        per_term.entry(ib).or_default().push((ia, weight, st.docs));
    }

    let mut edges: HashMap<String, Vec<(String, f64)>> = HashMap::new();
    let mut edge_list: Vec<LearnedEdge> = Vec::new();
    let mut term_ids_sorted: Vec<u32> = per_term.keys().copied().collect();
    term_ids_sorted.sort_by(|a, b| id_terms[*a as usize].cmp(&id_terms[*b as usize]));
    for tid in term_ids_sorted {
        let term = id_terms[tid as usize].clone();
        let mut list = per_term.remove(&tid).unwrap_or_default();
        list.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.2.cmp(&a.2))
                .then_with(|| id_terms[a.0 as usize].cmp(&id_terms[b.0 as usize]))
        });
        list.truncate(6);
        for (rid, weight, cooc) in list {
            let related = id_terms[rid as usize].clone();
            edges
                .entry(term.clone())
                .or_default()
                .push((related.clone(), weight));
            edge_list.push(LearnedEdge {
                term: term.clone(),
                related,
                weight: (weight * 1000.0).round() / 1000.0,
                cooc,
                kind: "learned".to_string(),
            });
        }
    }

    LearnModel { vocab, edges, edge_list }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(id: usize, domain: &str, title: &str, body: &str) -> Doc {
        Doc {
            id,
            url: format!("https://{domain}/p{id}"),
            domain: domain.to_string(),
            title: title.to_string(),
            meta_desc: String::new(),
            headings: String::new(),
            body: body.to_string(),
            lang: "fa".to_string(),
            published_at: String::new(),
            outlinks: Vec::new(),
            unsafe_flag: false,
        }
    }

    #[test]
    fn learns_vocab_and_cooccurrence_edges() {
        let docs = vec![
            mk(0, "divar.ir", "دیوار نیازمندی خرید و فروش", "دیوار بزرگترین سایت نیازمندی و آگهی خرید و فروش کالا"),
            mk(1, "other.ir", "نیازمندی خودرو", "نیازمندی خودرو و آگهی در دیوار"),
            mk(2, "python.org", "پایتون برنامه نویسی", "آموزش زبان پایتون برای برنامه نویسی"),
            mk(3, "example.org", "پایتون برنامه نویسی", "دانلود پایتون و محیط برنامه نویسی"),
        ];
        let m = learn_from_docs(&docs);
        assert!(m.vocab_len() > 5);
        assert!(m.related("دیوار").iter().any(|e| e.related == "نیازمندی"), "{:?}", m.related("دیوار"));
        assert!(m.related("پایتون").iter().any(|e| e.related == "برنامه" || e.related == "نویسی"), "{:?}", m.related("پایتون"));
        assert!(m.edge_list.iter().all(|e| e.weight > 0.0 && e.weight <= 1.0));
    }

    #[test]
    fn single_site_repetition_does_not_create_fake_edges() {
        // One site with many pages repeating the same template words must not
        // create an association (old algorithm gave این 1.0 via clamping).
        let mut docs = Vec::new();
        for i in 0..30 {
            docs.push(mk(
                i,
                "digiato.com",
                &format!("خرید تازه {}", i),
                "خرید خرید خرید دیجیاتو",
            ));
        }
        docs.push(mk(30, "other.ir", "دیوار املاک", "املاک و مستغلات"));
        let m = learn_from_docs(&docs);
        assert!(!m.related("خرید").iter().any(|e| e.related == "دیجیاتو"), "{:?}", m.related("خرید"));
    }

    #[test]
    fn rare_pairs_weigh_less_than_cross_domain_support() {
        let mut docs = Vec::new();
        // Strong cross-domain association (دانشگاه -> علوم) on 8 sites.
        for i in 0..8 {
            docs.push(mk(
                i,
                &format!("uni{i}.ac.ir"),
                "دانشگاه علوم پزشکی",
                "دانشگاه علوم پزشکی خدمات آموزشی و پژوهشی",
            ));
        }
        // Rare one-off cross-domain pair (آب -> فلامینگو) on 2 sites.
        docs.push(mk(20, "a.example", "آب فلامینگو", "آب و فلامینگو"));
        docs.push(mk(21, "b.example", "آب فلامینگو", "آب و فلامینگو"));
        let m = learn_from_docs(&docs);
        let strong = m
            .related("دانشگاه")
            .into_iter()
            .find(|e| e.related == "علوم")
            .expect("دانشگاه-علوم edge");
        let weak = m
            .related("آب")
            .into_iter()
            .find(|e| e.related == "فلامینگو")
            .expect("آب-فلامینگو edge");
        assert!(strong.weight > weak.weight, "strong={} weak={}", strong.weight, weak.weight);
        assert!(weak.weight <= 0.5, "rare pair should be shrunk: {}", weak.weight);
    }

    #[test]
    fn subdomains_of_one_site_count_as_one_domain() {
        // 70 redundant language-selector pages on different wikipedia
        // subdomains are one site, not 70 supporting domains.
        let mut docs = Vec::new();
        let hosts = [
            "en.wikipedia.org",
            "fa.wikipedia.org",
            "www.wikipedia.org",
            "wikisource.org",
            "www.wikidata.org",
            "outreach.wikimedia.org",
            "sv.wiktionary.org",
            "de.wikibooks.org",
            "fr.wikinews.org",
            "nl.wikivoyage.org",
        ];
        for (i, host) in hosts.iter().enumerate() {
            docs.push(mk(
                i,
                host,
                "Wikipedia language selector",
                "acèh alemannisch aragonés armãneashti bahasa basa batak",
            ));
        }
        for i in 0..5 {
            docs.push(mk(
                20 + i,
                &format!("blog.site{i}.example"),
                "یادداشت",
                "موضوع متفاوت برای زمینه آزمون",
            ));
        }
        let m = learn_from_docs(&docs);
        assert!(
            m.related("acèh").is_empty(),
            "one site's boilerplate must not form edges: {:?}",
            m.related("acèh")
        );
    }

    #[test]
    fn late_alphabet_body_terms_are_not_truncated_away() {
        // 80 ASCII filler tokens sort before Persian «پایتون». The old
        // alphabetical cap (56) silently dropped late-alphabet Persian words
        // from long pages; پایتون must still learn its associations.
        let mkdoc = |i: usize, dom: &str| {
            let filler: String = (0..80).map(|j| format!("f{i}x{j} ")).collect();
            mk(i, dom, "مقاله فناوری", &format!("{filler}زبان برنامه پایتون"))
        };
        let mut docs = vec![mkdoc(0, "a.example"), mkdoc(1, "b.example"), mkdoc(2, "c.example")];
        for i in 0..10 {
            docs.push(mk(10 + i, &format!("unrelated{i}.example"), "آموزش", &format!("موضوع دیگر شماره {i}")));
        }
        let m = learn_from_docs(&docs);
        assert!(
            m.related("پایتون").iter().any(|e| e.related == "زبان"),
            "پایتون should associate with زبان: {:?}",
            m.related("پایتون")
        );
    }

    #[test]
    fn multilingual_function_words_are_not_graph_nodes() {
        let docs = vec![
            mk(0, "da.example", "Artikel om noget", "af det som med efter artikel"),
            mk(1, "se.example", "Artikel om något", "av att och som med artikel"),
            mk(2, "de.example", "Artikel über etwas", "der die das und mit Artikel"),
            mk(3, "es.example", "Artículo sobre algo", "como sobre para por artículo"),
        ];
        let m = learn_from_docs(&docs);
        for bad in ["af", "det", "som", "med", "artikel", "como", "sobre", "para", "der", "die"] {
            assert!(m.related(bad).is_empty(), "noise token {bad} has edges: {:?}", m.related(bad));
        }
    }
}
