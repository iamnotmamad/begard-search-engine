import { useEffect, useMemo, useRef, useState } from 'react';
import { encodeQuery, jsonGet, jsonPost } from '../api';
import { Favicon, SourceCards, Spinner, TopBar, EmptyState, SiteFooter } from '../components';
import { Icon } from '../icons';
import { renderMarkdown, stripMarkdown } from '../markdown';
import { navigate } from '../router';
import { pick, useSettings } from '../settings';
import { useAiEnabled, useSafeSearchForced } from '../ai';
import type { AiEvent, AiSource, LiveFeedbackOut, SearchHit, SearchOut } from '../types';
import { useLocation } from '../router';
import { addHistory } from '../history';

interface OverviewState {
  status: string;
  sources: AiSource[];
  text: string;
  done: boolean;
  error: string | null;
  followups: string[];
  expanded: boolean;
}

function prettyUrl(url: string): string {
  const bare = url.replace(/^https?:\/\//, '').replace(/\/$/, '');
  return bare
    .split('/')
    .map((seg, i) => {
      if (i === 0) return seg;
      try {
        return decodeURIComponent(seg);
      } catch {
        return seg;
      }
    })
    .join('/');
}

function AiOverview({
  query,
  onSearchRelated,
  sites = [],
  news = [],
  full = false,
}: {
  query: string;
  onSearchRelated: (q: string) => void;
  sites?: { value: string; count: number }[];
  news?: SearchHit[];
  full?: boolean;
}) {
  const { lang, prefs } = useSettings();
  const safeForced = useSafeSearchForced();
  const safeSearchOn = safeForced || prefs.safeSearch;
  const [st, setSt] = useState<OverviewState>({
    status: '',
    sources: [],
    text: '',
    done: false,
    error: null,
    followups: [],
    expanded: false,
  });
  const answerRef = useRef<HTMLDivElement>(null);
  const [chatInput, setChatInput] = useState('');
  const [continuing, setContinuing] = useState(false);

  useEffect(() => {
    setSt({ status: '', sources: [], text: '', done: false, error: null, followups: [], expanded: false });
    const es = new EventSource(
      `/api/v1/ai/stream?${encodeQuery({ mode: 'overview', q: query, style: prefs.aiStyle, safe_search: safeSearchOn ? 1 : 0 })}`,
    );
    let raf = 0;
    let pending = '';
    let text = '';
    const paint = () => {
      raf = 0;
      if (pending) {
        text += pending;
        pending = '';
      }
      setSt((s) => ({ ...s, text }));
    };
    es.onmessage = (ev) => {
      let d: AiEvent;
      try {
        d = JSON.parse(ev.data);
      } catch {
        return;
      }
      if (d.type === 'status') {
        setSt((s) => ({ ...s, status: d.text }));
      } else if (d.type === 'sources') {
        setSt((s) => ({ ...s, sources: d.sources }));
      } else if (d.type === 'delta') {
        pending += d.text;
        if (!raf) raf = window.requestAnimationFrame(paint);
      } else if (d.type === 'done') {
        if (pending) {
          text += pending;
          pending = '';
        }
        if (raf) window.cancelAnimationFrame(raf);
        setSt((s) => ({ ...s, text, done: true, followups: d.followups || [] }));
        es.close();
      } else if (d.type === 'error') {
        setSt((s) => ({ ...s, error: d.message, done: true }));
        es.close();
      }
    };
    es.onerror = () => {
      setSt((s) => (s.done ? s : { ...s, error: pick(lang, 'ارتباط با عامل هوش مصنوعی قطع شد.', 'AI agent connection failed.'), done: true }));
      es.close();
    };
    return () => {
      if (raf) window.cancelAnimationFrame(raf);
      es.close();
    };
  }, [query, prefs.aiStyle, lang, safeSearchOn]);

  const t = (f: string, e: string) => pick(lang, f, e);
  const hasSources = st.sources.length > 0;
  const loading = !st.text && !st.error;
  // Show only the first paragraph by default on the results page; "more"
  // expands the card and pushes the boxes below down, "^" collapses again.
  const paragraphs = st.text.split(/\n\s*\n/);
  const hasMore = paragraphs.length > 1;
  const leadText = paragraphs[0];
  const extraText = paragraphs.slice(1).join('\n\n');
  const expanded = st.expanded || full || !hasMore;
  // Continue the conversation from this AI Overview: seed an AI Mode thread
  // with the original question + generated answer (and sources), then either
  // open it or send the inline follow-up inside that same thread.
  const seedAndContinue = async (followUp?: string) => {
    if (continuing) return;
    const question = (followUp || '').trim();
    setContinuing(true);
    try {
      const seeded = await jsonPost<{ thread: { id: number } }>('/api/v1/ai/threads', {
        title: query,
        mode: 'ai',
        messages: [
          { role: 'user', content: query, sources: [] },
          ...(st.text ? [{ role: 'assistant', content: st.text, sources: st.sources }] : []),
        ],
      });
      const id = seeded?.thread?.id;
      if (id) {
        setContinuing(false);
        navigate(`/ai?${encodeQuery({ thread: id, q: question || undefined })}`);
        return;
      }
    } catch {
      /* fall back to the normal AI Mode entry */
    }
    setContinuing(false);
    navigate(`/ai?${encodeQuery({ q: question || query })}`);
  };
  const askAi = () => {
    const question = chatInput.trim();
    if (!question) return;
    setChatInput('');
    void seedAndContinue(question);
  };

  return (
    <>
    <section className={`ai-card${st.expanded ? ' expanded' : ''}`} aria-label={t('پاسخ هوش مصنوعی', 'AI Overview')}>
      <div className="ai-card-main">
        <header className="ai-card-head">
          <span className="ai-mark"><Icon name="sparkles" size={17} /></span>
          <h2>{t('پاسخ هوش مصنوعی', 'AI Overview')}</h2>
          {st.done && !st.error && (
            <span className="ai-card-badge">{st.sources.length ? t(`${st.sources.length} منبع`, `${st.sources.length} sources`) : t('بدون منبع', 'No sources')}</span>
          )}
        </header>

        {loading && (
          <div className="ai-loading">
            <div className="ai-stage">
              <span className="pulse-dot" />
              <span>{st.status || t('در حال خواندن منابع…', 'Reading sources…')}</span>
            </div>
            <div className="shimmer" style={{ width: '94%' }} />
            <div className="shimmer" style={{ width: '78%' }} />
            <div className="shimmer" style={{ width: '86%' }} />
          </div>
        )}

        {st.error && !st.text && (
          <p className="ai-error">{t('پاسخ هوش مصنوعی در دسترس نیست.', 'AI answer is unavailable.')} <span>{st.error}</span></p>
        )}

        {st.text && (
          <>
            <div ref={answerRef} className={`ai-answer md${expanded ? ' is-expanded' : ''}`}>
              <div className="ai-answer-lead" dangerouslySetInnerHTML={{ __html: renderMarkdown(full || !extraText ? st.text : leadText) }} />
              {!full && extraText && (
                <div className={`ai-answer-extra${expanded ? ' open' : ''}`}>
                  <div className="ai-answer-extra-inner">
                    <div dangerouslySetInnerHTML={{ __html: renderMarkdown(extraText) }} />
                  </div>
                </div>
              )}
            </div>
            {!full && hasMore && (
              <div className="ai-answer-controls">
                <button
                  type="button"
                  className={`ai-more-btn${st.expanded ? ' collapse' : ''}`}
                  onClick={() => setSt((s) => ({ ...s, expanded: !s.expanded }))}
                  aria-label={st.expanded ? t('نمایش کمتر', 'Show less') : t('نمایش بیشتر', 'Show more')}
                >
                  {st.expanded ? t('کمتر', 'Less') : t('بیشتر', 'More')}
                  <Icon name={st.expanded ? 'chevronUp' : 'chevronDown'} size={15} />
                </button>
                <form
                  className="ai-chat-mini"
                  onSubmit={(e) => {
                    e.preventDefault();
                    askAi();
                  }}
                >
                  <input
                    value={chatInput}
                    onChange={(e) => setChatInput(e.target.value)}
                    placeholder={t('سؤالت را بپرس و وارد چت AI شو…', 'Ask a follow-up and enter AI chat…')}
                    aria-label={t('پرسش از هوش مصنوعی', 'Ask AI')}
                  />
                  <button type="submit" aria-label={t('ارسال', 'Send')} disabled={!chatInput.trim()}>
                    <Icon name="send" size={15} />
                  </button>
                </form>
              </div>
            )}
          </>
        )}

        {st.done && st.text && (
          <div className="ai-card-actions">
            <button
              type="button"
              className="text-btn"
              onClick={() => {
                navigator.clipboard?.writeText(st.text).catch(() => {});
              }}
            >
              <Icon name="copy" size={15} /> {t('کپی پاسخ', 'Copy answer')}
            </button>
            <button type="button" className="text-btn" disabled={continuing} onClick={() => void seedAndContinue()}>
              <Icon name="sparkles" size={15} /> {t('ادامه در AI Mode', 'Continue in AI Mode')}
            </button>
          </div>
        )}

        {st.followups.length > 0 && (
          <div className="followup-chips">
            {st.followups.slice(0, 3).map((f) => (
              <button type="button" key={f} onClick={() => onSearchRelated(f)}>{f}</button>
            ))}
          </div>
        )}
      </div>

      {hasSources && (
        <aside className="ai-card-side">
          <div className="ai-side-label">{t('منابع', 'Sources')}</div>
          <SourceCards sources={st.sources} lang={lang} />
        </aside>
      )}
    </section>
    {(sites.length > 0 || news.length > 0) && (
      <section className="ai-related" aria-label={t('سایت‌ها و اخبار مرتبط', 'Related sites and news')}>
        {sites.length > 0 && (
          <div className="ai-related-block">
            <div className="ai-related-head">
              <Icon name="globe" size={15} />
              <h3>{t('سایت‌های مرتبط', 'Related sites')}</h3>
            </div>
            <div className="ai-related-sites">
              {sites.slice(0, 6).map((site) => (
                <button
                  type="button"
                  className="ai-related-site"
                  key={site.value}
                  onClick={() => onSearchRelated(`site:${site.value}`)}
                >
                  <Favicon domain={site.value} size={20} />
                  <span>
                    <strong>{site.value.replace(/^www\./, '')}</strong>
                    <small>{t(`${site.count} نتیجه`, `${site.count} results`)}</small>
                  </span>
                </button>
              ))}
            </div>
          </div>
        )}
        {news.length > 0 && (
          <div className="ai-related-block">
            <div className="ai-related-head">
              <Icon name="clock" size={15} />
              <h3>{t('اخبار مرتبط', 'Related news')}</h3>
            </div>
            <div className="ai-related-news">
              {news.slice(0, 4).map((n) => (
                <a key={n.url} href={n.url} target="_blank" rel="noopener noreferrer" className="ai-related-news-card">
                  <span className="ai-related-news-meta">
                    <Favicon domain={n.domain} size={14} />
                    {n.domain.replace(/^www\./, '')}
                    {n.published_at && <time>{formatDate(n.published_at)}</time>}
                  </span>
                  <strong>{n.title || n.url}</strong>
                </a>
              ))}
            </div>
          </div>
        )}
      </section>
    )}
    </>
  );
}

function ResultSkeleton() {
  return (
    <div className="results-skeleton">
      {[0, 1, 2, 3].map((i) => (
        <div className="skel-result" key={i}>
          <div className="shimmer" style={{ width: '22%', height: 10 }} />
          <div className="shimmer" style={{ width: '62%', height: 16 }} />
          <div className="shimmer" style={{ width: '92%', height: 11 }} />
          <div className="shimmer" style={{ width: '74%', height: 11 }} />
        </div>
      ))}
    </div>
  );
}

type Section = 'all' | 'ai' | 'news' | 'sites';

function ResultArticle({ r, forceDate }: { r: SearchHit; forceDate?: boolean }) {
  const { prefs } = useSettings();
  return (
    <article className="result" key={`${r.url}-${r.rank}`}>
      <div className="result-site">
        <Favicon domain={r.domain} size={18} />
        <div className="result-site-text">
          <span className="result-domain">{r.domain.replace(/^www\./, '')}</span>
          <span className="result-url">{prettyUrl(r.url)}</span>
        </div>
      </div>
      <h3 className="result-title">
        <a href={r.url} target="_blank" rel="noopener noreferrer">{r.title || r.url}</a>
      </h3>
      <p
        className="result-snippet"
        dangerouslySetInnerHTML={{ __html: r.snippet_html || '' }}
      />
      {(forceDate || prefs.resultDates) && r.published_at && (
        <span className="result-date">{formatDate(r.published_at)}</span>
      )}
      {r.sitelinks && r.sitelinks.length > 0 && (
        <div className="sitelinks">
          {r.sitelinks.slice(0, 6).map((s) => (
            <a key={s.url} href={s.url} target="_blank" rel="noopener noreferrer">
              {s.title || s.url}
            </a>
          ))}
        </div>
      )}
    </article>
  );
}

function formatDate(raw: string): string {
  const m = raw.match(/^(\d{4})-(\d{2})-(\d{2})/);
  if (!m) return raw;
  try {
    return new Intl.DateTimeFormat('fa-IR', { year: 'numeric', month: 'long', day: 'numeric' }).format(
      new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3])),
    );
  } catch {
    return raw;
  }
}

const FB_BOOST_KEY = 'begard_fb_boost_v1';

// One-shot marker set before reloading after a dislike: the reloaded results
// request asks the AI sorter for the agent-improved ordering even when the
// user's saved AI sorting preference is off.
function readFeedbackBoost(query: string): string | null {
  if (!query) return null;
  try {
    const raw = sessionStorage.getItem(FB_BOOST_KEY);
    if (!raw) return null;
    const o = JSON.parse(raw) as { q?: string; ts?: number };
    if (o?.q === query && typeof o.ts === 'number' && Date.now() - o.ts < 180000) return query;
  } catch {
    /* ignore */
  }
  return null;
}

export function ResultsPage() {
  const { prefs, lang } = useSettings();
  const safeForced = useSafeSearchForced();
  const safeSearchOn = safeForced || prefs.safeSearch;
  const loc = useLocation();
  const aiEnabled = useAiEnabled();
  const params = useMemo(() => new URLSearchParams(loc.search), [loc.search]);
  const q = (params.get('q') || '').trim();
  const page = Math.max(0, parseInt(params.get('page') || '0', 10) || 0);
  const rawSection = params.get('section');
  const rawTab = params.get('tab');
  const rawSort = params.get('sort');
  const section: Section =
    rawSection === 'news' || rawTab === 'news' || rawSort === 'newest'
      ? 'news'
      : rawSection === 'sites' || rawTab === 'sites'
        ? 'sites'
        : (rawSection === 'ai' || rawTab === 'ai') && aiEnabled
          ? 'ai'
          : 'all';

  const [out, setOut] = useState<SearchOut | null>(null);
  const [aiNews, setAiNews] = useState<SearchHit[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [boostQuery] = useState<string | null>(() => readFeedbackBoost(q));
  const [fbState, setFbState] = useState<
    'idle' | 'sending-like' | 'sending-dislike' | 'liked' | 'disliked' | 'error'
  >('idle');
  const [fbError, setFbError] = useState<string | null>(null);
  const aiSortOn = prefs.aiSort || (boostQuery !== null && boostQuery === q);

  useEffect(() => {
    setFbState('idle');
    setFbError(null);
  }, [q]);

  useEffect(() => {
    if (boostQuery !== null && boostQuery === q) {
      try {
        sessionStorage.removeItem(FB_BOOST_KEY);
      } catch {
        /* ignore */
      }
    }
  }, [boostQuery, q]);

  useEffect(() => {
    if (!q || !aiEnabled) {
      setAiNews([]);
      return;
    }
    let alive = true;
    jsonGet<SearchOut>(
      `/api/v1/search?${encodeQuery({
        q,
        section: 'news',
        sort: 'newest',
        limit: 4,
        safe_search: safeSearchOn ? 1 : 0,
      })}`,
    )
      .then((d) => {
        if (alive) setAiNews((d.results || []).slice(0, 4));
      })
      .catch(() => {
        if (alive) setAiNews([]);
      });
    return () => {
      alive = false;
    };
  }, [q, aiEnabled, safeSearchOn]);

  useEffect(() => {
    if (!q) {
      setOut(null);
      setLoading(false);
      return;
    }
    if (page === 0) addHistory(q);
    let alive = true;
    setLoading(true);
    setError(null);
    jsonGet<SearchOut>(
      `/api/v1/search?${encodeQuery({
        q,
        page,
        limit: 10,
        section: section === 'news' ? 'news' : undefined,
        sort: section === 'news' ? 'newest' : undefined,
        ai_sort: aiSortOn ? 1 : undefined,
        safe_search: safeSearchOn ? 1 : 0,
      })}`,
    )
      .then((d) => {
        if (!alive) return;
        setOut(d);
        setLoading(false);
        document.title = `${q} — ${pick(lang, 'بگرد', 'Begard')}`;
        window.scrollTo({ top: 0, behavior: 'auto' });
      })
      .catch((e) => {
        if (!alive) return;
        setError(e.message || 'Search failed');
        setLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [q, page, section, lang, aiSortOn, safeSearchOn]);

  const t = (f: string, e: string) => pick(lang, f, e);

  const goSection = (next: Section, nextPage = 0) => {
    const sp = new URLSearchParams();
    if (q) sp.set('q', q);
    if (next !== 'all') sp.set('section', next);
    if (nextPage > 0) sp.set('page', String(nextPage));
    navigate(`/search?${sp.toString()}`);
  };

  const copyLink = () => {
    navigator.clipboard?.writeText(window.location.href).catch(() => {});
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1200);
  };

  const results = out?.results || [];
  const domainCards = (out?.facets.domains || []).slice(0, 12);
  const totalPages = out?.total_pages || 0;
  const showAiSidebar = aiEnabled && section === 'all' && q && prefs.aiOverview && out && results.length > 0;
  const showResultsList = !loading && out && q && (section === 'all' || section === 'news') && results.length > 0;
  const showEmpty = !loading && out && q && results.length === 0 && (section === 'all' || section === 'news');
  const fbPending = fbState === 'sending-like' || fbState === 'sending-dislike';

  const sendFeedback = async (vote: 'like' | 'dislike') => {
    if (fbPending) return;
    setFbError(null);
    setFbState(vote === 'like' ? 'sending-like' : 'sending-dislike');
    try {
      const res = await jsonPost<LiveFeedbackOut>('/api/v1/live-feedback', {
        query: q,
        vote,
        page,
        section: section === 'news' ? 'news' : 'all',
        safe_search: safeSearchOn ? '1' : '0',
        results: results.slice(0, 20).map((r) => ({
          rank: r.rank,
          title: r.title,
          url: r.url,
          domain: r.domain,
        })),
      });
      if (vote === 'like') {
        setFbState('liked');
        return;
      }
      setFbState('disliked');
      if (res.refresh) {
        try {
          sessionStorage.setItem(FB_BOOST_KEY, JSON.stringify({ q, ts: Date.now() }));
        } catch {
          /* ignore */
        }
        // Refresh exactly once; the one-shot session marker makes the reloaded
        // page apply the AI agent's improved ordering.
        window.setTimeout(() => window.location.reload(), 450);
      }
    } catch (e: any) {
      setFbError(e?.message || t('ثبت بازخورد ناموفق بود.', 'Could not submit feedback.'));
      setFbState('error');
    }
  };

  return (
    <div className="app-page">
      <TopBar query={q} compactSearch />
      <main className="results-main">
        {q && (
          <nav className="section-tabs" aria-label={t('بخش‌های جستجو', 'Search sections')}>
            <div className="section-tab-list" role="tablist">
              <button
                type="button"
                role="tab"
                aria-selected={section === 'all'}
                className={`section-tab${section === 'all' ? ' active' : ''}`}
                onClick={() => goSection('all')}
              >
                <Icon name="search" size={15} />
                <span>{t('همه', 'All')}</span>
              </button>
              {aiEnabled && (
                <button
                  type="button"
                  role="tab"
                  aria-selected={section === 'ai'}
                  className={`section-tab ai-tab${section === 'ai' ? ' active' : ''}`}
                  onClick={() => goSection('ai')}
                >
                  <Icon name="sparkles" size={15} />
                  <span>{t('هوش مصنوعی', 'AI')}</span>
                </button>
              )}
              <button
                type="button"
                role="tab"
                aria-selected={section === 'news'}
                className={`section-tab${section === 'news' ? ' active' : ''}`}
                onClick={() => goSection('news')}
              >
                <Icon name="clock" size={15} />
                <span>{t('اخبار', 'News')}</span>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={section === 'sites'}
                className={`section-tab${section === 'sites' ? ' active' : ''}`}
                onClick={() => goSection('sites')}
              >
                <Icon name="globe" size={15} />
                <span>{t('سایت‌ها', 'Sites')}</span>
              </button>
            </div>
            <button type="button" className="icon-btn small section-copy" onClick={copyLink} title={t('کپی پیوند', 'Copy link')} aria-label={t('کپی پیوند', 'Copy link')}>
              <Icon name={copied ? 'check' : 'copy'} size={16} />
            </button>
          </nav>
        )}

        {q && out?.did_you_mean && section !== 'ai' && (
          <div className="didmean">
            {t('شاید منظورتان این بود:', 'Did you mean:')}{' '}
            <button type="button" className="link-btn strong" onClick={() => navigate(`/search?${encodeQuery({ q: out.did_you_mean || '' })}`)}>
              {out.did_you_mean}
            </button>
          </div>
        )}

        {q && out && !loading && boostQuery === q && out.ai_sorted && section !== 'ai' && (
          <div className="ai-sort-status feedback-boost" role="status" aria-live="polite">
            <Icon name="sparkles" size={15} />
            <span>
              {t(
                'بازخورد شما ثبت شد؛ ایجنت بهبود نتایج، نتایج را بازبینی کرد.',
                'Feedback logged; the result agent reviewed and improved the results.',
              )}
            </span>
            {out.ai_sort_used_llm && (
              <span className="boost-tag">{t('بازچینی با مدل', 'Model re-ranked')}</span>
            )}
          </div>
        )}

        {section === 'ai' && aiEnabled && q && (
          <section className="section-ai">
            <header className="section-head">
              <span className="section-head-dot" />
              <h2>{t('پاسخ هوش مصنوعی', 'AI Answer')}</h2>
              <span className="section-head-sub">{t('بر پایهٔ نتایج ایندکس‌شده', 'Grounded in indexed results')}</span>
            </header>
            <AiOverview query={q} full sites={domainCards} news={aiNews} onSearchRelated={(nq) => navigate(`/search?${encodeQuery({ q: nq })}`)} />
          </section>
        )}

        {section !== 'ai' && (
          <div className={`results-layout${showAiSidebar ? ' has-ai' : ''}`}>
            <div className="results-col">
              {!q && (
                <EmptyState
                  icon="search"
                  title={t('چیزی برای جستجو بنویسید', 'Type something to search')}
                  hint={t('در کادر بالا جستجو کنید یا از AI Mode بپرسید.', 'Use the search box above or ask AI Mode.')}
                />
              )}

              {loading && <ResultSkeleton />}

              {error && <EmptyState icon="info" title={t('خطا در جستجو', 'Search failed')} hint={error} />}

              {section === 'sites' && !loading && out && q && domainCards.length > 0 && (
                <>
                  <header className="section-head">
                    <span className="section-head-dot" />
                    <h2>{t('سایت‌های مرتبط', 'Relevant sites')}</h2>
                    <span className="section-head-sub">{t(`${domainCards.length} دامنه`, `${domainCards.length} domains`)}</span>
                  </header>
                  <section className="site-grid">
                    {domainCards.map((d) => (
                      <button
                        key={d.value}
                        type="button"
                        className="site-tile"
                        onClick={() => navigate(`/search?${encodeQuery({ q: `site:${d.value}` })}`)}
                      >
                        <Favicon domain={d.value} size={22} />
                        <span>
                          <strong>{d.value.replace(/^www\./, '')}</strong>
                          <small>{t(`${d.count} نتیجه`, `${d.count} results`)}</small>
                        </span>
                      </button>
                    ))}
                  </section>
                </>
              )}

              {section === 'sites' && !loading && out && q && domainCards.length === 0 && (
                <EmptyState
                  icon="globe"
                  title={t('سایتی پیدا نشد', 'No sites found')}
                  hint={t('برای این جستجو دامنه‌ای در ایندکس نیست.', 'No domains in the index match this search.')}
                />
              )}

              {section === 'news' && !loading && out && q && results.length > 0 && (
                <header className="section-head">
                  <span className="section-head-dot" />
                  <h2>{t('اخبار', 'News')}</h2>
                  <span className="section-head-sub">{t(`${results.length} خبر تازه`, `${results.length} recent articles`)}</span>
                </header>
              )}

              {showResultsList && (
                <section className={`results-list${section === 'news' ? ' news-list' : ''}`} aria-label={t('نتایج جستجو', 'Search results')}>
                  {results.map((r) => (
                    <ResultArticle key={`${r.url}-${r.rank}`} r={r} forceDate={section === 'news'} />
                  ))}
                </section>
              )}

              {showEmpty && (
                <EmptyState
                  icon={section === 'news' ? 'clock' : 'search'}
                  title={
                    section === 'news'
                      ? t('خبری برای این جستجو پیدا نشد', 'No news articles found')
                      : t('نتیجه‌ای پیدا نشد', 'No results found')
                  }
                  hint={
                    section === 'news'
                      ? t(
                          'بخش اخبار فقط مقاله‌های خبری را نشان می‌دهد؛ برای دیدن همهٔ نتایج به «همه» برگردید.',
                          'News only shows real news articles; switch back to All to see every result.',
                        )
                      : out.suggestions?.length
                        ? t('این عبارت‌ها را امتحان کنید: ', 'Try one of these: ') + out.suggestions.slice(0, 4).join('، ')
                        : t('عبارت کوتاه‌تر یا متفاوتی را امتحان کنید.', 'Try a shorter or different query.')
                  }
                />
              )}

              {!loading && out && results.length > 0 && (section === 'all' || section === 'news') && totalPages > 1 && (
                <nav className="pager" aria-label={t('صفحه‌بندی', 'Pagination')}>
                  <button type="button" className="pager-btn" disabled={page <= 0} onClick={() => goSection(section, page - 1)}>
                    <Icon name="chevronRight" size={16} /> {t('قبلی', 'Previous')}
                  </button>
                  <span className="pager-info">{t(`صفحهٔ ${page + 1} از ${totalPages}`, `Page ${page + 1} of ${totalPages}`)}</span>
                  <button type="button" className="pager-btn" disabled={page + 1 >= totalPages} onClick={() => goSection(section, page + 1)}>
                    {t('بعدی', 'Next')} <Icon name="chevronLeft" size={16} />
                  </button>
                </nav>
              )}

              {!loading && out && out.suggestions && out.suggestions.length > 0 && results.length > 0 && section === 'all' && (
                <div className="query-suggestions">
                  <span>{t('پیشنهاد:', 'Try:')}</span>
                  {out.suggestions.slice(0, 4).map((s) => (
                    <button type="button" key={s} className="suggestion-chip" onClick={() => navigate(`/search?${encodeQuery({ q: s })}`)}>
                      {s}
                    </button>
                  ))}
                </div>
              )}

              {q && !loading && out && !error && (section === 'all' || section === 'news') && (
                <section
                  className={`live-feedback${fbState === 'liked' || fbState === 'disliked' ? ' done' : ''}`}
                  aria-label={t('بازخورد زنده', 'Live feedback')}
                >
                  <div className="live-feedback-head">
                    <span className="live-feedback-badge">
                      <Icon name="message" size={15} />
                    </span>
                    <span className="live-feedback-q">
                      {t('از نتایج راضی بودید؟', 'Were you satisfied with the results?')}
                    </span>
                  </div>
                  {(fbState === 'liked' || fbState === 'disliked') && (
                    <span className="live-feedback-thanks" role="status">
                      {fbState === 'liked'
                        ? t('ممنون! بازخورد شما در لاگ کاربری ثبت شد.', 'Thanks! Your feedback was logged.')
                        : t(
                            'بازخورد و نتایج ثبت شد؛ صفحه برای بهبود نتایج تازه‌سازی می‌شود…',
                            'Feedback and results logged; refreshing to improve results…',
                          )}
                    </span>
                  )}
                  {fbState !== 'liked' && fbState !== 'disliked' && (
                    <div className="live-feedback-actions">
                      <button
                        type="button"
                        className="live-feedback-btn like"
                        onClick={() => void sendFeedback('like')}
                        disabled={fbPending}
                        aria-label={t('از نتایج راضی بودم', 'I liked the results')}
                      >
                        <Icon name="thumbUp" size={15} />
                        <span>
                          {fbState === 'sending-like' ? t('در حال ثبت…', 'Sending…') : t('راضی بودم', 'Like')}
                        </span>
                      </button>
                      <button
                        type="button"
                        className="live-feedback-btn dislike"
                        onClick={() => void sendFeedback('dislike')}
                        disabled={fbPending}
                        aria-label={t('از نتایج راضی نبودم', 'I disliked the results')}
                      >
                        <Icon name="thumbDown" size={15} />
                        <span>
                          {fbState === 'sending-dislike'
                            ? t('ایجنت در حال جست‌وجو و بهبود نتایج…', 'Agent is fetching and improving results…')
                            : t('راضی نبودم', 'Dislike')}
                        </span>
                      </button>
                    </div>
                  )}
                  {fbState === 'error' && (
                    <span className="live-feedback-error" role="alert">
                      {fbError || t('ثبت بازخورد ناموفق بود.', 'Could not submit feedback.')}
                    </span>
                  )}
                </section>
              )}
            </div>

            {showAiSidebar && (
              <aside className="ai-col" aria-label={t('هوش مصنوعی', 'AI')}>
                <AiOverview query={q} sites={domainCards} news={aiNews} onSearchRelated={(nq) => navigate(`/search?${encodeQuery({ q: nq })}`)} />
              </aside>
            )}
          </div>
        )}
      </main>
      <SiteFooter />
    </div>
  );
}
