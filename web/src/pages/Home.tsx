import { useEffect, useState } from 'react';
import { jsonGet } from '../api';
import { AccountMenu, Favicon, SearchBox, SiteFooter } from '../components';
import { Icon, LogoMark } from '../icons';
import { useAuth } from '../auth';
import { useAiEnabled } from '../ai';
import { navigate } from '../router';
import { pick, useSettings } from '../settings';
import type { HomeOut } from '../types';

function fmt(n: number, lang: string): string {
  try {
    return n.toLocaleString(lang === 'fa' ? 'fa-IR' : 'en-US');
  } catch {
    return String(n);
  }
}

function shortDate(raw: string): string {
  const t = raw.trim();
  if (!t) return '';
  const m = /^([^\sT]+)/.exec(t);
  return m ? m[1] : '';
}

function PostSkeleton() {
  return (
    <div className="home-post-card skeleton">
      <div className="shimmer" style={{ width: '38%', height: 12 }} />
      <div className="shimmer" style={{ width: '86%', height: 16 }} />
      <div className="shimmer" style={{ width: '94%', height: 11 }} />
      <div className="shimmer" style={{ width: '72%', height: 11 }} />
    </div>
  );
}

export function HomePage() {
  const { lang, openSettings } = useSettings();
  const { me } = useAuth();
  const aiEnabled = useAiEnabled();
  const [home, setHome] = useState<HomeOut | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    document.title = pick(lang, 'بگرد — جستجوی ساده و هوشمند', 'Begard — simple, smart search');
  }, [lang]);

  useEffect(() => {
    let alive = true;
    jsonGet<HomeOut>('/api/v1/home')
      .then((d) => {
        if (alive) setHome(d);
      })
      .catch(() => {
        if (alive) setFailed(true);
      });
    return () => {
      alive = false;
    };
  }, []);

  const t = (f: string, e: string) => pick(lang, f, e);
  const posts = home?.recent_posts || [];
  const domains = home?.top_domains || [];
  const maxDocs = Math.max(1, ...domains.slice(0, 6).map((d) => d.docs));
  const st = home?.stats;
  const langFa = home?.languages.find((l) => l.value === 'fa')?.count || 0;
  const langEn = home?.languages.find((l) => l.value === 'en')?.count || 0;
  const langTotal = Math.max(1, home?.languages.reduce((a, b) => a + b.count, 0) || 1);
  const qTotal = Math.max(1, (st?.queue_pending || 0) + (st?.queue_crawled || 0) + (st?.queue_failed || 0));

  return (
    <div className="home-page">
      <header className="home-top">
        {aiEnabled && (
          <button type="button" className="home-ai-cta" onClick={() => navigate('/ai')}>
            <Icon name="sparkles" size={16} />
            <span>{t('شروع گفتگو با AI Mode', 'Start an AI Mode chat')}</span>
          </button>
        )}
        <div className="home-top-actions">
          <button type="button" className="icon-btn" onClick={openSettings} aria-label={t('تنظیمات', 'Settings')} title={t('تنظیمات', 'Settings')}>
            <Icon name="settings" size={19} />
          </button>
          <AccountMenu />
        </div>
      </header>

      <main className="home-main">
        <section className="home-hero">
          <div className="home-mark" aria-hidden="true">
            <LogoMark size={64} />
          </div>
          <h1 className="home-wordmark">بگرد</h1>
          <p className="home-tagline">{t('جستجو در وب و پاسخ از دل منابع، ساده و دقیق', 'Search the web and get answers from the sources, simply and precisely')}</p>
          <div className="home-search">
            <SearchBox autoFocus={false} />
          </div>
        </section>

        <section className="home-panels" aria-label={t('مجله‌ها و آمار بگرد', 'Magazines and Begard stats')}>
          <div className="home-section-head">
            <h2>{t('تازه‌های مجله‌ها و سایت‌ها', 'Fresh from magazines & sites')}</h2>
            <span>{t('آخرین نوشته‌های ایندکس‌شده', 'Latest indexed articles')}</span>
          </div>
          <div className="home-posts-grid">
            {!home && !failed && [0, 1, 2, 3, 4, 5].map((i) => <PostSkeleton key={i} />)}
            {posts.slice(0, 6).map((p) => (
              <a className="home-post-card" key={p.url} href={p.url} target="_blank" rel="noopener noreferrer">
                <div className="home-post-meta">
                  <Favicon domain={p.domain} size={17} />
                  <span className="home-post-domain">{p.domain.replace(/^www\./, '')}</span>
                  {p.topic && <span className="home-post-topic">{p.topic}</span>}
                  {p.published_at && <time className="home-post-date">{shortDate(p.published_at)}</time>}
                </div>
                <h3>{p.title}</h3>
                {p.snippet && <p>{p.snippet}</p>}
              </a>
            ))}
          </div>

          {st && (
            <div className="home-stats-grid">
              <button type="button" className="home-stat-card" onClick={() => navigate('/about')}>
                <div className="stat-card-head">
                  <span className="stat-icon"><Icon name="globe" size={17} /></span>
                  <span>{t('ایندکس وب', 'Web index')}</span>
                </div>
                <div className="stat-big">
                  <strong>{fmt(st.docs, lang)}</strong>
                  <span>{t('سند', 'documents')}</span>
                </div>
                <div className="stat-sub">{t(`${fmt(st.domains, lang)} دامنه · ${fmt(st.vocabulary, lang)} واژه`, `${fmt(st.domains, lang)} domains · ${fmt(st.vocabulary, lang)} terms`)}</div>
                <div className="chart-cols" role="img" aria-label={t('نمودار تعداد سند در دامنه‌های برتر', 'Documents per top domain')}>
                  {domains.slice(0, 6).map((d) => (
                    <div className="chart-col-wrap" key={d.domain} title={`${d.domain}: ${d.docs}`}>
                      <div className="chart-col" style={{ height: `${Math.max(14, Math.round((d.docs / maxDocs) * 100))}%` }} />
                      <span>{d.domain.split('.')[0].slice(0, 5)}</span>
                    </div>
                  ))}
                </div>
              </button>

              <button type="button" className="home-stat-card" onClick={() => navigate('/about')}>
                <div className="stat-card-head">
                  <span className="stat-icon"><Icon name="sparkles" size={17} /></span>
                  <span>{t('دانش آموخته', 'Learned knowledge')}</span>
                </div>
                <div className="stat-big">
                  <strong>{fmt(st.learned_edges, lang)}</strong>
                  <span>{t('پیوند معنایی', 'associations')}</span>
                </div>
                <div className="stat-sub">{t(`${fmt(st.vocabulary, lang)} واژه در واژگان سیستم`, `${fmt(st.vocabulary, lang)} terms in vocabulary`)}</div>
                <div className="chart-langs" role="img" aria-label={t('نمودار زبان اسناد', 'Documents by language')}>
                  <div className="chart-lang-row">
                    <span>{t('فارسی', 'Persian')}</span>
                    <div className="chart-track"><i style={{ width: `${Math.round((langFa / langTotal) * 100)}%` }} /></div>
                    <b>{fmt(langFa, lang)}</b>
                  </div>
                  <div className="chart-lang-row">
                    <span>{t('انگلیسی', 'English')}</span>
                    <div className="chart-track alt"><i style={{ width: `${Math.round((langEn / langTotal) * 100)}%` }} /></div>
                    <b>{fmt(langEn, lang)}</b>
                  </div>
                </div>
              </button>

              <button type="button" className="home-stat-card" onClick={() => navigate('/about')}>
                <div className="stat-card-head">
                  <span className="stat-icon"><Icon name="sliders" size={17} /></span>
                  <span>{t('صف خزنده', 'Crawler queue')}</span>
                </div>
                <div className="stat-big">
                  <strong>{fmt(st.queue_pending, lang)}</strong>
                  <span>{t('در انتظار', 'pending')}</span>
                </div>
                <div className="stat-sub">{t(`${fmt(st.queue_crawled, lang)} خزیده · ${fmt(st.queue_failed, lang)} ناموفق`, `${fmt(st.queue_crawled, lang)} crawled · ${fmt(st.queue_failed, lang)} failed`)}</div>
                <div className="chart-stack" role="img" aria-label={t('نمودار وضعیت صف خزنده', 'Crawler queue status')}>
                  <i className="seg-pending" style={{ width: `${Math.round((st.queue_pending / qTotal) * 100)}%` }} />
                  <i className="seg-crawled" style={{ width: `${Math.round((st.queue_crawled / qTotal) * 100)}%` }} />
                  <i className="seg-failed" style={{ width: `${Math.round((st.queue_failed / qTotal) * 100)}%` }} />
                </div>
                <div className="chart-legend">
                  <span><i className="dot-pending" />{t('در انتظار', 'Pending')}</span>
                  <span><i className="dot-crawled" />{t('خزیده', 'Crawled')}</span>
                  <span><i className="dot-failed" />{t('ناموفق', 'Failed')}</span>
                </div>
              </button>
            </div>
          )}
        </section>
      </main>

      <SiteFooter />
    </div>
  );
}
