import { useCallback, useEffect, useMemo, useState } from 'react';
import { jsonGet, jsonPost, encodeQuery } from '../api';
import { EmptyState, PageHero, SiteFooter, Spinner, TopBar } from '../components';
import { Icon } from '../icons';
import { pick, useSettings } from '../settings';

interface Control {
  paused: boolean;
  auto_enabled: boolean;
  interval_secs: number;
  batch: number;
  window_override: number;
  max_pending: number;
  max_discovery_rows: number;
  recrawl_enabled: boolean;
  follow_discovery: boolean;
  discovery_enabled: boolean;
  allow_domains: string[];
  block_domains: string[];
  safe_search_forced: boolean;
  search_agent: boolean | null;
  ai_sort: boolean | null;
  web_fetch: boolean | null;
  rescue: boolean | null;
  sorter_agent: boolean | null;
  finder_helper_agent: boolean | null;
  result_agent: boolean | null;
}

interface QueueRow {
  url: string;
  domain: string;
  depth: number;
  priority: number;
  status: string;
  attempts: number;
  source: string;
  updated_at: number;
  last_error: string;
}

interface AuditEntry {
  id: number;
  ts: number;
  actor: string;
  action: string;
  detail: string;
}

interface SuggestedUrl {
  url: string;
  domain: string;
  created_at: number;
  status: string;
  attempts: number;
}

interface DomainStat {
  domain: string;
  fetches: number;
  new_pages: number;
  stale_streak: number;
  productivity: number;
  updated_at: number;
}

interface DiscoveryStatus {
  enabled: boolean;
  backend: string;
  interval_secs: number;
  daily_limit: number;
  queries_today: number;
  results_per_query: number;
  last_attempt_unix: number;
  last_run_unix: number;
  last_query: string;
  last_error: string;
  total_queries: number;
  total_results: number;
  total_queued: number;
}

interface AdminStatus {
  ok: boolean;
  now: number;
  control: Control;
  discovery: DiscoveryStatus;
  effective: {
    auto: boolean;
    paused: boolean;
    auto_loop_on: boolean;
    window: number;
    safe_search_forced: boolean;
    search_agent: boolean;
    ai_sort: boolean;
    web_fetch: boolean;
    rescue: boolean;
    sorter_agent: boolean;
    finder_helper_agent: boolean;
    result_agent: boolean;
  };
  counts: { pending: number; in_progress: number; crawled: number; failed: number };
  queue_status_source: { status: string; source: string; count: number }[];
  top_domains: { domain: string; pending: number; in_progress: number; failed: number; crawled: number }[];
  failures: QueueRow[];
  audit: AuditEntry[];
  suggestions: SuggestedUrl[];
  domains: DomainStat[];
  http_cache: { rows: number; due: number };
  seen_urls: number;
  docs: number;
  unsafe_docs?: number;
  vocabulary: number;
  learned_edges: number;
  crawler: Record<string, any>;
  workers: { workers: number; new_site: number; main_section: number; misc_page: number };
  rss_mb: number;
}

interface QueueOut {
  ok: boolean;
  total: number;
  limit: number;
  offset: number;
  items: QueueRow[];
}

type Tab = 'overview' | 'queue' | 'controls' | 'domains' | 'audit';

const STATUSES = ['all', 'pending', 'in_progress', 'failed', 'crawled'];
const SOURCES = ['all', 'user-suggest', 'web-discovery', 'recrawl', 'page', 'outlink', 'seed', 'admin'];
const PAGE_SIZE = 40;

type FlagKey =
  | 'search_agent'
  | 'ai_sort'
  | 'web_fetch'
  | 'rescue'
  | 'sorter_agent'
  | 'finder_helper_agent'
  | 'result_agent';

const OPTIONAL_FLAGS: { key: FlagKey; fa: string; en: string; faHint: string; enHint: string }[] = [
  { key: 'search_agent', fa: 'عامل جستجو (پاسخ هوش مصنوعی)', en: 'Search agent (AI Overview & AI Mode)', faHint: 'پاسخ‌های هوش مصنوعی و حالت گفتگو', enHint: 'AI Overview answers and AI Mode chat' },
  { key: 'ai_sort', fa: 'مرتب‌سازی نتایج با هوش مصنوعی', en: 'AI result sorting', faHint: 'مرتب‌سازی ۵۰ نتیجهٔ اول بر اساس ارتباط و جست‌وجوی ایمن', enHint: 'Reorders the top 50 results and applies Safe Search checks' },
  { key: 'web_fetch', fa: 'واکشی زندهٔ صفحه‌ها', en: 'Live web fetch', faHint: 'خواندن متن کامل صفحه‌های سالم با محدودیت امنیتی', enHint: 'Fetches full text of safe pages with SSRF guards' },
  { key: 'rescue', fa: 'جست‌وجوی بیرونی و خزش کمکی', en: 'External search rescue', faHint: 'جست‌وجوی بدون کلید ddgs و ایندکس صفحه‌های تازه وقتی نتیجه کم/ضعیف است', enHint: 'Keyless ddgs search + crawl/index when local results are weak or sparse' },
  { key: 'sorter_agent', fa: 'عامل مرتب‌سازی واژگان و سایت‌ها', en: 'Lexicon/site sorter agent', faHint: 'غنی‌سازی واژگان، ترجمه و موضوع‌های سایت‌ها', enHint: 'Enriches words, translations and site topics' },
  { key: 'finder_helper_agent', fa: 'عامل یابندهٔ مدل', en: 'Finder-helper agent', faHint: 'آزمایش و انتخاب بهترین مدل سازگار برای مرتب‌سازی', enHint: 'Benchmarks and picks a compatible sorter model' },
  { key: 'result_agent', fa: 'عامل کیفیت نتیجه‌ها', en: 'Result-quality agent', faHint: 'بازبینی دوره‌ای جست‌وجوهای ضعیف و بهبود خودکار', enHint: 'Periodically rescues weak queries in the background' },
];

function fmtTime(ts: number) {
  if (!ts) return '—';
  try {
    return new Date(ts * 1000).toLocaleString();
  } catch {
    return String(ts);
  }
}

function statusColor(s: string) {
  if (s === 'crawled') return 'is-done';
  if (s === 'failed') return 'is-failed';
  if (s === 'in_progress') return 'is-live';
  return 'is-queued';
}

export function AdminCrawlPage() {
  const { lang } = useSettings();
  const t = (fa: string, en: string) => pick(lang, fa, en);
  const [tab, setTab] = useState<Tab>('overview');
  const [status, setStatus] = useState<AdminStatus | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [autoRefresh, setAutoRefresh] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);

  // queue state
  const [qStatus, setQStatus] = useState('all');
  const [qSource, setQSource] = useState('all');
  const [qDomain, setQDomain] = useState('');
  const [qText, setQText] = useState('');
  const [qSort, setQSort] = useState('priority');
  const [qOffset, setQOffset] = useState(0);
  const [queue, setQueue] = useState<QueueOut | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());

  // add form
  const [addText, setAddText] = useState('');
  const [addPriority, setAddPriority] = useState(2000);
  const [addDepth, setAddDepth] = useState(0);
  const [addSource, setAddSource] = useState('admin');
  const [addKick, setAddKick] = useState(false);

  // controls draft
  const [draft, setDraft] = useState<Control | null>(null);
  const [allowText, setAllowText] = useState('');
  const [blockText, setBlockText] = useState('');

  // purge
  const [purgeDomain, setPurgeDomain] = useState('');

  const flash = (msg: string) => {
    setNotice(msg);
    window.setTimeout(() => setNotice((cur) => (cur === msg ? null : cur)), 5000);
  };

  const loadStatus = useCallback(async () => {
    try {
      const d = await jsonGet<AdminStatus>('/api/v1/admin/crawl/status');
      setStatus(d);
      if (!draft) {
        setDraft(d.control);
        setAllowText(d.control.allow_domains.join(', '));
        setBlockText(d.control.block_domains.join(', '));
      }
      setError(null);
    } catch (e: any) {
      setError(e?.message || 'failed to load status');
    } finally {
      setLoading(false);
    }
  }, [draft]);

  const loadQueue = useCallback(async () => {
    const qs = encodeQuery({
      status: qStatus === 'all' ? undefined : qStatus,
      source: qSource === 'all' ? undefined : qSource,
      domain: qDomain.trim() || undefined,
      q: qText.trim() || undefined,
      sort: qSort,
      limit: PAGE_SIZE,
      offset: qOffset,
    });
    try {
      const d = await jsonGet<QueueOut>(`/api/v1/admin/crawl/queue?${qs}`);
      setQueue(d);
      setError(null);
    } catch (e: any) {
      setError(e?.message || 'failed to load queue');
    }
  }, [qStatus, qSource, qDomain, qText, qSort, qOffset]);

  useEffect(() => {
    void loadStatus();
  }, [loadStatus]);

  useEffect(() => {
    void loadQueue();
  }, [loadQueue]);

  useEffect(() => {
    if (!autoRefresh) return;
    const id = window.setInterval(() => {
      void loadStatus();
      if (tab === 'queue') void loadQueue();
    }, 4000);
    return () => window.clearInterval(id);
  }, [autoRefresh, loadStatus, loadQueue, tab]);

  const refreshAll = () => {
    void loadStatus();
    void loadQueue();
  };

  const postControl = async (patch: Partial<Control>, label: string) => {
    setBusy(label);
    try {
      const d = await jsonPost<{ ok: boolean; control: Control; error?: string }>('/api/v1/admin/crawl/control', patch);
      if (!d.ok) throw new Error(d.error || 'control update failed');
      setDraft(d.control);
      setAllowText(d.control.allow_domains.join(', '));
      setBlockText(d.control.block_domains.join(', '));
      flash(t('تنظیمات خزش ذخیره شد و بلافاصله اعمال می‌شود.', 'Crawl control saved and applied live.'));
      await loadStatus();
    } catch (e: any) {
      setError(e?.message || 'control update failed');
    } finally {
      setBusy(null);
    }
  };

  const togglePause = () => {
    if (!status) return;
    void postControl({ paused: !status.control.paused }, status.control.paused ? 'resume' : 'pause');
  };
  const toggleAuto = () => {
    if (!status) return;
    void postControl({ auto_enabled: !status.control.auto_enabled }, 'auto');
  };

  const runDiscovery = async () => {
    setBusy('discovery-run');
    try {
      const d = await jsonPost<any>('/api/v1/admin/crawl/discovery/run', {});
      const r = d.report || {};
      if (r.skipped) {
        flash(t(`کشف وب اجرا نشد: ${r.skipped}`, `Web discovery skipped: ${r.skipped}`));
      } else if (r.error) {
        setError(t(`خطای کشف وب: ${r.error}`, `Web discovery error: ${r.error}`));
      } else {
        flash(
          t(
            `کشف وب: پرس‌وجوی «${r.query ?? ''}» → ${r.results ?? 0} نتیجه، ${r.queued ?? 0} افزوده به صف`,
            `Web discovery: “${r.query ?? ''}” → ${r.results ?? 0} results, ${r.queued ?? 0} queued`,
          ),
        );
      }
      await loadStatus();
    } catch (e: any) {
      setError(e?.message || 'web discovery failed');
    } finally {
      setBusy(null);
    }
  };

  const tick = async (force: boolean) => {
    setBusy('tick');
    try {
      const d = await jsonPost<{ ok: boolean; report: any }>('/api/v1/admin/crawl/tick', { force });
      flash(
        t(
          `تیک خزش انجام شد: تلاش ${d.report?.attempted ?? 0}، افزوده ${d.report?.added_docs ?? 0}، ناموفق ${d.report?.failed ?? 0}`,
          `Tick finished: attempted ${d.report?.attempted ?? 0}, added ${d.report?.added_docs ?? 0}, failed ${d.report?.failed ?? 0}`,
        ),
      );
      refreshAll();
    } catch (e: any) {
      setError(e?.message || 'tick failed');
    } finally {
      setBusy(null);
    }
  };

  const queueAction = async (body: Record<string, unknown>, label: string) => {
    setBusy(label);
    try {
      const d = await jsonPost<any>('/api/v1/admin/crawl/queue/action', body);
      flash(`✓ ${label}${d?.removed !== undefined ? ` — ${t('حذف', 'removed')} ${d.removed}` : ''}${d?.requeued !== undefined ? ` — ${t('بازگردانی', 'requeued')} ${d.requeued}` : ''}`);
      setSelected(new Set());
      await Promise.all([loadQueue(), loadStatus()]);
    } catch (e: any) {
      setError(e?.message || `${label} failed`);
    } finally {
      setBusy(null);
    }
  };

  const addUrls = async () => {
    if (!addText.trim()) return;
    setBusy('add');
    try {
      const d = await jsonPost<any>('/api/v1/admin/crawl/queue/add', {
        text: addText,
        priority: Number(addPriority) || 2000,
        depth: Number(addDepth) || 0,
        source: addSource || 'admin',
        kick: addKick,
        requeue: true,
      });
      flash(
        t(
          `افزوده شد: ${d.added}، موجود: ${d.existing}، ردشده: ${d.skipped?.length ?? 0}`,
          `Added ${d.added}, existing ${d.existing}, skipped ${d.skipped?.length ?? 0}`,
        ) + (d.kicked ? t(' (تیک فوری شروع شد)', ' (immediate tick started)') : ''),
      );
      if (d.skipped?.length) {
        setError(d.skipped.slice(0, 5).join(' · '));
      }
      setAddText('');
      await Promise.all([loadQueue(), loadStatus()]);
    } catch (e: any) {
      setError(e?.message || 'add failed');
    } finally {
      setBusy(null);
    }
  };

  const saveControls = () => {
    if (!draft) return;
    const list = (s: string) =>
      s
        .split(/[,\n]/)
        .map((x) => x.trim())
        .filter(Boolean);
    void postControl({ ...draft, allow_domains: list(allowText), block_domains: list(blockText) }, 'control');
  };

  const purgeDomainAction = async (domain: string, queueOnly: boolean) => {
    if (!domain.trim()) return;
    if (!window.confirm(t(`حذف کامل ${domain} از صف و ایندکس؟`, `Purge ${domain} from queue and index?`))) return;
    setBusy('purge');
    try {
      const d = await jsonPost<any>('/api/v1/admin/crawl/purge-domain', {
        domain,
        queue: true,
        index: !queueOnly,
      });
      flash(
        t(
          `پاکسازی ${d.domain}: صف ${d.queue_removed}، سند ${d.docs_removed}`,
          `Purged ${d.domain}: queue ${d.queue_removed}, docs ${d.docs_removed}`,
        ),
      );
      await Promise.all([loadStatus(), loadQueue()]);
    } catch (e: any) {
      setError(e?.message || 'purge failed');
    } finally {
      setBusy(null);
    }
  };

  const toggleSel = (url: string) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(url)) next.delete(url);
      else next.add(url);
      return next;
    });
  };

  const selectedUrls = useMemo(() => Array.from(selected), [selected]);

  const bulk = async (action: string, extra: Record<string, unknown> = {}) => {
    if (!selectedUrls.length) return;
    setBusy(action);
    try {
      for (const url of selectedUrls) {
        await jsonPost('/api/v1/admin/crawl/queue/action', { action, url, ...extra });
      }
      flash(
        t(
          `${selectedUrls.length} مورد «${action}» شد.`,
          `Applied ${action} to ${selectedUrls.length} URL(s).`,
        ),
      );
      setSelected(new Set());
      await Promise.all([loadQueue(), loadStatus()]);
    } catch (e: any) {
      setError(e?.message || 'bulk action failed');
    } finally {
      setBusy(null);
    }
  };

  if (loading && !status) {
    return (
      <div className="app-page admin-page">
        <TopBar compactSearch />
        <main className="admin-main">
          <Spinner label={t('در حال بارگذاری پنل مدیریت خزش…', 'Loading crawl admin…')} />
        </main>
      </div>
    );
  }

  if (!status?.ok) {
    return (
      <div className="app-page admin-page">
        <TopBar compactSearch />
        <main className="admin-main">
          <PageHero
            icon={<Icon name="sliders" size={32} />}
            title={t('پنل مدیریت خزش', 'Crawl admin')}
            subtitle={t('وضعیت خزنده در دسترس نیست.', 'Crawler status is unavailable.')}
          />
          <div className="admin-card">
            <p className="admin-error">{error || t('خطای ناشناخته', 'Unknown error')}</p>
          </div>
        </main>
      </div>
    );
  }

  const c = status.control;
  const totals = status.counts;
  const showControls = draft || c;

  return (
    <div className="app-page admin-page">
      <TopBar compactSearch />
      <main className="admin-main">
        <PageHero
          icon={<Icon name="sliders" size={32} />}
          title={t('پنل مدیریت خزش', 'Crawl management console')}
          subtitle={t(
            'کنترل کامل صف خزش، سرعت، دامنه‌ها، چرخهٔ تازه‌سازی، پیشنهادها و گزارش رویدادها — همه زنده و بدون نیاز به راه‌اندازی مجدد.',
            'Full live control over the crawl frontier, speed, domains, recrawl rotation, suggestions and audit — no server restart needed.',
          )}
        />

        {notice && (
          <div className="admin-banner ok" role="status">
            <Icon name="check" size={16} />
            <span>{notice}</span>
          </div>
        )}
        {error && (
          <div className="admin-banner err" role="alert">
            <Icon name="info" size={16} />
            <span>{error}</span>
            <button type="button" className="text-btn" onClick={() => setError(null)}>
              {t('بستن', 'Dismiss')}
            </button>
          </div>
        )}

        {/* Live status cards */}
        <section className="admin-stats">
          <div className="admin-stat">
            <span className="admin-stat-label">{t('صف (در انتظار)', 'Pending')}</span>
            <strong>{totals.pending.toLocaleString()}</strong>
          </div>
          <div className="admin-stat">
            <span className="admin-stat-label">{t('در حال خزش', 'In progress')}</span>
            <strong>{totals.in_progress.toLocaleString()}</strong>
          </div>
          <div className="admin-stat">
            <span className="admin-stat-label">{t('خزش‌شده', 'Crawled')}</span>
            <strong>{totals.crawled.toLocaleString()}</strong>
          </div>
          <div className="admin-stat bad">
            <span className="admin-stat-label">{t('ناموفق', 'Failed')}</span>
            <strong>{totals.failed.toLocaleString()}</strong>
          </div>
          <div className="admin-stat">
            <span className="admin-stat-label">{t('اسناد ایندکس', 'Indexed docs')}</span>
            <strong>{status.docs.toLocaleString()}</strong>
          </div>
          <div className="admin-stat">
            <span className="admin-stat-label">{t('پنجرهٔ فعال', 'Active window')}</span>
            <strong>
              {status.effective.window} / {status.workers.workers}
            </strong>
          </div>
          <div className="admin-stat">
            <span className="admin-stat-label">RSS</span>
            <strong>{status.rss_mb} MB</strong>
          </div>
          <div className="admin-stat">
            <span className="admin-stat-label">{t('کش HTTP', 'HTTP cache')}</span>
            <strong>
              {status.http_cache.rows.toLocaleString()}
              <small> / {status.http_cache.due} {t('سررسید', 'due')}</small>
            </strong>
          </div>
        </section>

        <div className="admin-toolbar">
          <div className={`admin-state-pill${c.paused ? ' paused' : status.effective.auto_loop_on ? ' live' : ' off'}`}>
            <i />
            {c.paused
              ? t('خزش متوقف (Paused)', 'Crawl paused')
              : status.effective.auto_loop_on
                ? t('خزندهٔ خودکار فعال', 'Auto-crawl running')
                : t('خزندهٔ خودکار خاموش', 'Auto-crawl off')}
          </div>
          <button type="button" className="btn ghost" onClick={togglePause} disabled={busy === 'pause' || busy === 'resume'}>
            <Icon name={c.paused ? 'play' : 'close'} size={15} />
            {c.paused ? t('ادامه', 'Resume') : t('توقف', 'Pause')}
          </button>
          <button type="button" className="btn ghost" onClick={toggleAuto} disabled={busy === 'auto'}>
            {c.auto_enabled ? t('خاموش کردن خودکار', 'Disable auto') : t('روشن کردن خودکار', 'Enable auto')}
          </button>
          <button type="button" className="btn ghost" onClick={() => tick(false)} disabled={busy === 'tick'}>
            <Icon name="play" size={15} />
            {t('تیک فوری', 'Tick now')}
          </button>
          <button type="button" className="btn ghost" onClick={() => tick(true)} disabled={busy === 'tick'}>
            <Icon name="sparkles" size={15} />
            {t('تیک اجباری', 'Force tick')}
          </button>
          <span className="admin-spacer" />
          <label className="admin-check">
            <input type="checkbox" checked={autoRefresh} onChange={(e) => setAutoRefresh(e.target.checked)} />
            {t('به‌روزرسانی خودکار', 'Auto refresh')}
          </label>
          <button type="button" className="btn ghost" onClick={refreshAll}>
            {t('بازخوانی', 'Refresh')}
          </button>
        </div>

        <nav className="admin-tabs" role="tablist">
          {(
            [
              ['overview', t('نمای کلی', 'Overview')],
              ['queue', t('صف خزش', 'Frontier')],
              ['controls', t('کنترل‌ها', 'Controls')],
              ['domains', t('دامنه‌ها', 'Domains')],
              ['audit', t('رویدادها', 'Audit & suggestions')],
            ] as [Tab, string][]
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={tab === id}
              className={`admin-tab${tab === id ? ' active' : ''}`}
              onClick={() => setTab(id)}
            >
              {label}
            </button>
          ))}
        </nav>

        {tab === 'overview' && (
          <section className="admin-grid two">
            <div className="admin-card">
              <h2>{t('صف بر اساس وضعیت و منبع', 'Frontier by status & source')}</h2>
              {status.queue_status_source.length === 0 ? (
                <EmptyState title={t('صف خالی است', 'Frontier is empty')} />
              ) : (
                <div className="admin-table-wrap">
                  <table className="admin-table">
                    <thead>
                      <tr>
                        <th>{t('وضعیت', 'Status')}</th>
                        <th>{t('منبع', 'Source')}</th>
                        <th>{t('تعداد', 'Count')}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {status.queue_status_source.slice(0, 24).map((r) => (
                        <tr key={`${r.status}-${r.source}`}>
                          <td>
                            <span className={`admin-pill ${statusColor(r.status)}`}>{r.status}</span>
                          </td>
                          <td><code>{r.source}</code></td>
                          <td>{r.count.toLocaleString()}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>

            <div className="admin-card">
              <h2>{t('دامنه‌های پرصف', 'Top pending domains')}</h2>
              {status.top_domains.length === 0 ? (
                <EmptyState title={t('دامنه‌ای نیست', 'No domains yet')} />
              ) : (
                <div className="admin-table-wrap">
                  <table className="admin-table">
                    <thead>
                      <tr>
                        <th>{t('دامنه', 'Domain')}</th>
                        <th>P</th>
                        <th>IP</th>
                        <th>F</th>
                        <th>C</th>
                        <th />
                      </tr>
                    </thead>
                    <tbody>
                      {status.top_domains.map((d) => (
                        <tr key={d.domain}>
                          <td><code>{d.domain}</code></td>
                          <td>{d.pending}</td>
                          <td>{d.in_progress}</td>
                          <td>{d.failed}</td>
                          <td>{d.crawled}</td>
                          <td>
                            <button
                              type="button"
                              className="admin-mini-btn"
                              onClick={() => {
                                setQDomain(d.domain);
                                setQOffset(0);
                                setTab('queue');
                              }}
                            >
                              {t('نمایش', 'Show')}
                            </button>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>

            <div className="admin-card">
              <h2>{t('خطاهای اخیر', 'Recent failures')}</h2>
              {status.failures.length === 0 ? (
                <EmptyState title={t('خطایی ثبت نشده', 'No failures recorded')} icon="check" />
              ) : (
                <ul className="admin-list">
                  {status.failures.map((r) => (
                    <li key={r.url}>
                      <div className="admin-list-main">
                        <code>{r.domain}</code>
                        <span className="admin-pill is-failed">x{r.attempts}</span>
                        <span className="admin-err-text">{r.last_error || '—'}</span>
                      </div>
                      <div className="admin-list-actions">
                        <button
                          type="button"
                          className="admin-mini-btn"
                          onClick={() => queueAction({ action: 'retry', url: r.url }, 'retry')}
                        >
                          {t('تلاش مجدد', 'Retry')}
                        </button>
                        <button
                          type="button"
                          className="admin-mini-btn danger"
                          onClick={() => queueAction({ action: 'delete', url: r.url }, 'delete')}
                        >
                          {t('حذف', 'Delete')}
                        </button>
                      </div>
                    </li>
                  ))}
                </ul>
              )}
              <div className="admin-actions-row">
                <button
                  type="button"
                  className="btn ghost"
                  onClick={() => queueAction({ action: 'retry_failed' }, 'retry_failed')}
                >
                  {t('تلاش مجدد همهٔ ناموفق‌ها', 'Retry all failed')}
                </button>
                <button
                  type="button"
                  className="btn ghost danger"
                  onClick={() => {
                    if (window.confirm(t('همهٔ ردیف‌های ناموفق حذف شوند؟', 'Delete all failed rows?')))
                      void queueAction({ action: 'clear_failed' }, 'clear_failed');
                  }}
                >
                  {t('حذف همهٔ ناموفق‌ها', 'Clear failed')}
                </button>
              </div>
            </div>

            <div className="admin-card admin-discovery-card">
              <div className="admin-card-head">
                <h2>{t('کشف از جست‌وجوی وب (بدون API)', 'Web search discovery (no API)')}</h2>
                <label className="admin-switch">
                  <span>{status.discovery?.enabled ? t('روشن', 'On') : t('خاموش', 'Off')}</span>
                  <button
                    type="button"
                    role="switch"
                    aria-checked={!!status.discovery?.enabled}
                    className={`switch${status.discovery?.enabled ? ' on' : ''}`}
                    disabled={busy === 'discovery'}
                    onClick={() => void postControl({ discovery_enabled: !status.discovery?.enabled }, 'discovery')}
                  >
                    <span />
                  </button>
                </label>
              </div>
              <p className="admin-muted">
                {t(
                  'با کتابخانهٔ ddgs (بدون کلید API) نتایج جست‌وجوی عمومی وب برای شکاف‌های جست‌وجوی کاربران، جست‌وجوهای پرطرفدار و موضوعات منتخب فارسی واکشی می‌شود؛ نشانی‌های فیلترشده با اولویت بالا وارد صف خزش می‌شوند و مثل بقیه خزیده و ایندکس می‌شوند.',
                  'The keyless ddgs library queries public web search engines for under-served user searches, popular queries and curated Persian topics; filtered URLs enter the frontier at high priority and are crawled/indexed like any other page. No API key is needed.',
                )}
              </p>
              {status.discovery && (
                <dl className="admin-kv">
                  <dt>{t('روش / موتور', 'Method / engines')}</dt>
                  <dd>
                    ddgs · {status.discovery.backend === 'auto'
                      ? t('خودکار (Yandex → Yahoo → Brave → …)', 'auto (Yandex → Yahoo → Brave → …)')
                      : status.discovery.backend}
                    {' '}· {t('بدون کلید API', 'no API key')}
                  </dd>
                  <dt>{t('سهمیه امروز', 'Today’s quota')}</dt>
                  <dd>
                    {status.discovery.queries_today} / {status.discovery.daily_limit}
                  </dd>
                  <dt>{t('فاصله / نتایج', 'Interval / results')}</dt>
                  <dd>
                    {status.discovery.interval_secs}s · {status.discovery.results_per_query}{' '}
                    {t('نتیجه در هر پرس‌وجو', 'results per query')}
                  </dd>
                  <dt>{t('آخرین پرس‌وجو', 'Last query')}</dt>
                  <dd>{status.discovery.last_query || '—'}</dd>
                  <dt>{t('آخرین اجرا', 'Last run')}</dt>
                  <dd>{fmtTime(status.discovery.last_run_unix)}</dd>
                  <dt>{t('جمع کل', 'Totals')}</dt>
                  <dd>
                    {t('پرس‌وجو', 'queries')} {status.discovery.total_queries} ·{' '}
                    {t('نتیجه', 'results')} {status.discovery.total_results} ·{' '}
                    {t('صف‌شده', 'queued')} {status.discovery.total_queued}
                  </dd>
                  {status.discovery.last_error && (
                    <>
                      <dt>{t('آخرین خطا', 'Last error')}</dt>
                      <dd className="admin-err-text">{status.discovery.last_error}</dd>
                    </>
                  )}
                </dl>
              )}
              <div className="admin-actions-row">
                <button
                  type="button"
                  className="btn ghost"
                  onClick={runDiscovery}
                  disabled={busy === 'discovery-run'}
                >
                  <Icon name="sparkles" size={15} />
                  {t('اجرای همین حالا', 'Run discovery now')}
                </button>
                <span className="admin-muted">
                  {t(
                    'اجرای دستی فاصلهٔ زمانی را نادیده می‌گیرد ولی سهمیهٔ روزانه را رعایت می‌کند.',
                    'Manual run ignores the interval throttle but still respects the daily quota.',
                  )}
                </span>
              </div>
            </div>

            <div className="admin-card admin-safety-card">
              <div className="admin-card-head">
                <h2>{t('جست‌وجوی ایمن و قابلیت‌های اختیاری', 'Safe Search & optional flags')}</h2>
                <label className="admin-switch">
                  <span>
                    {t('جست‌وجوی ایمن اجباری', 'Safe Search forced')}:{' '}
                    {c.safe_search_forced ? t('روشن', 'On') : t('خاموش', 'Off')}
                  </span>
                  <button
                    type="button"
                    role="switch"
                    aria-checked={c.safe_search_forced}
                    className={`switch${c.safe_search_forced ? ' on' : ''}`}
                    disabled={busy === 'safe-search'}
                    onClick={() => void postControl({ safe_search_forced: !c.safe_search_forced }, 'safe-search')}
                  >
                    <span />
                  </button>
                </label>
              </div>
              <p className="admin-muted">
                {t(
                  'وقتی روشن باشد، جست‌وجوی ایمن برای همهٔ کاربران اجباری است و کاربر نمی‌تواند آن را خاموش کند؛ محتوای مستهجن، خشونت‌آمیز و غیراخلاقی در پایگاه داده با برچسب unsafe ذخیره و از نتیجه‌ها حذف می‌شود. وقتی خاموش باشد، هر کاربر خودش جست‌وجوی ایمن را در تنظیمات روشن یا خاموش می‌کند.',
                  'When on, Safe Search is enforced for every user and the user toggle is locked; adult, violent and immoral pages are tagged unsafe in the database and removed from results. When off, each user chooses Safe Search in Settings.',
                )}
              </p>
              <dl className="admin-kv">
                <dt>{t('سندهای برچسب‌خورده unsafe', 'Docs tagged unsafe')}</dt>
                <dd>{status.unsafe_docs ?? 0}</dd>
                {OPTIONAL_FLAGS.map((f) => (
                  <div key={f.key} className="admin-kv-row">
                    <dt>{t(f.fa, f.en)}</dt>
                    <dd>
                      {status.effective?.[f.key] ? t('فعال', 'active') : t('غیرفعال', 'off')}
                      {' · '}
                      {c[f.key] === null
                        ? t('پیش‌فرض سرور', 'server default')
                        : c[f.key]
                          ? t('اجبار روشن', 'forced on')
                          : t('اجبار خاموش', 'forced off')}
                    </dd>
                  </div>
                ))}
              </dl>
              <div className="admin-actions-row">
                <button
                  type="button"
                  className="btn ghost"
                  onClick={() => setTab('controls')}
                >
                  <Icon name="settings" size={15} />
                  {t('تنظیم قابلیت‌های اختیاری', 'Configure optional flags')}
                </button>
              </div>
            </div>

            <div className="admin-card">
              <h2>{t('کنترل سریع', 'Quick control')}</h2>
              <dl className="admin-kv">
                <dt>{t('توقف', 'Paused')}</dt><dd>{String(c.paused)}</dd>
                <dt>{t('خودکار', 'Auto enabled')}</dt><dd>{String(c.auto_enabled)}</dd>
                <dt>{t('فاصلهٔ تیک', 'Interval')}</dt><dd>{c.interval_secs}s</dd>
                <dt>{t('اندازهٔ دسته', 'Batch')}</dt><dd>{c.batch === 0 ? t('کل استخر', 'full pool') : c.batch}</dd>
                <dt>{t('بازنویسی پنجره', 'Window override')}</dt><dd>{c.window_override === 0 ? t('خودکار (AIMD)', 'adaptive (AIMD)') : c.window_override}</dd>
                <dt>{t('سقف صف', 'Max pending')}</dt><dd>{c.max_pending === 0 ? t('پیش‌فرض', 'default') : c.max_pending.toLocaleString()}</dd>
                <dt>{t('کشف صفحه‌به‌صفحه', 'Follow discovery')}</dt><dd>{String(c.follow_discovery)}</dd>
                <dt>{t('سقف کشف هر تیک', 'Discovery rows/tick')}</dt><dd>{c.max_discovery_rows}</dd>
                <dt>{t('بازخزش', 'Recrawl rotation')}</dt><dd>{String(c.recrawl_enabled)}</dd>
                <dt>{t('کشف وب', 'Web discovery')}</dt><dd>{c.discovery_enabled ? t('روشن', 'on') : t('خاموش', 'off')}</dd>
                <dt>{t('دامنه‌های مجاز', 'Allow list')}</dt><dd>{c.allow_domains.length ? c.allow_domains.join(', ') : t('همه', 'all')}</dd>
                <dt>{t('دامنه‌های مسدود', 'Block list')}</dt><dd>{c.block_domains.length ? c.block_domains.join(', ') : '—'}</dd>
              </dl>
              <p className="admin-muted">
                {t('آخرین چرخه', 'Last cycle')}: {fmtTime(Number(status.crawler?.last_cycle_unix) || 0)} · {t('چرخه‌ها', 'cycles')}{' '}
                {status.crawler?.cycles ?? 0} · {t('تلاش‌شده در آخرین تیک', 'last attempted')}{' '}
                {status.crawler?.last_attempted ?? 0}
              </p>
            </div>
          </section>
        )}

        {tab === 'queue' && (
          <section className="admin-card">
            <div className="admin-add-box">
              <h2>{t('افزودن نشانی به صف', 'Add URLs to frontier')}</h2>
              <textarea
                rows={3}
                value={addText}
                onChange={(e) => setAddText(e.target.value)}
                placeholder={t(
                  'هر خط یک نشانی؛ دامنهٔ بدون طرح هم قبول است: example.ir/path',
                  'One URL per line; bare domains accepted: example.ir/path',
                )}
              />
              <div className="admin-add-row">
                <label>
                  {t('اولویت', 'Priority')}
                  <input type="number" value={addPriority} onChange={(e) => setAddPriority(Number(e.target.value))} />
                </label>
                <label>
                  {t('عمق', 'Depth')}
                  <input type="number" value={addDepth} onChange={(e) => setAddDepth(Number(e.target.value))} />
                </label>
                <label>
                  {t('منبع', 'Source')}
                  <input value={addSource} onChange={(e) => setAddSource(e.target.value)} />
                </label>
                <label className="admin-check">
                  <input type="checkbox" checked={addKick} onChange={(e) => setAddKick(e.target.checked)} />
                  {t('تیک فوری', 'Immediate tick')}
                </label>
                <button type="button" className="btn primary" onClick={addUrls} disabled={busy === 'add' || !addText.trim()}>
                  <Icon name="plus" size={15} />
                  {t('افزودن', 'Add')}
                </button>
              </div>
            </div>

            <div className="admin-filter-row">
              <select value={qStatus} onChange={(e) => { setQStatus(e.target.value); setQOffset(0); setSelected(new Set()); }}>
                {STATUSES.map((s) => (
                  <option key={s} value={s}>{s === 'all' ? t('همه وضعیت‌ها', 'All statuses') : s}</option>
                ))}
              </select>
              <select value={qSource} onChange={(e) => { setQSource(e.target.value); setQOffset(0); setSelected(new Set()); }}>
                {SOURCES.map((s) => (
                  <option key={s} value={s}>{s === 'all' ? t('همه منابع', 'All sources') : s}</option>
                ))}
              </select>
              <input
                placeholder={t('دامنه…', 'domain…')}
                value={qDomain}
                onChange={(e) => { setQDomain(e.target.value); setQOffset(0); }}
              />
              <input
                placeholder={t('جستجو در صف (نشانی/خطا)…', 'search queue (url/error)…')}
                value={qText}
                onChange={(e) => { setQText(e.target.value); setQOffset(0); }}
              />
              <select value={qSort} onChange={(e) => setQSort(e.target.value)}>
                <option value="priority">{t('اولویت', 'Priority')}</option>
                <option value="updated">{t('تازه‌ترین', 'Updated')}</option>
                <option value="attempts">{t('تلاش‌ها', 'Attempts')}</option>
                <option value="url">{t('نشانی', 'URL')}</option>
                <option value="domain">{t('دامنه', 'Domain')}</option>
              </select>
              <button
                type="button"
                className="btn ghost"
                onClick={() => {
                  setQStatus('all');
                  setQSource('all');
                  setQDomain('');
                  setQText('');
                  setQSort('priority');
                  setQOffset(0);
                }}
              >
                {t('پاک کردن فیلتر', 'Clear')}
              </button>
            </div>

            <div className="admin-bulk-row">
              <span className="admin-muted">
                {queue?.total ?? 0} {t('ردیف', 'rows')} · {selectedUrls.length} {t('انتخاب‌شده', 'selected')}
              </span>
              <span className="admin-spacer" />
              <button type="button" className="admin-mini-btn" disabled={!selectedUrls.length || !!busy} onClick={() => bulk('requeue')}>
                {t('بازگردانی', 'Requeue')}
              </button>
              <button type="button" className="admin-mini-btn" disabled={!selectedUrls.length || !!busy} onClick={() => bulk('boost', { delta: 1000 })}>
                {t('تقویت +۱۰۰۰', 'Boost +1000')}
              </button>
              <button type="button" className="admin-mini-btn danger" disabled={!selectedUrls.length || !!busy} onClick={() => {
                if (window.confirm(t('حذف موارد انتخاب‌شده؟', 'Delete selected URLs?'))) void bulk('delete');
              }}>
                {t('حذف انتخاب‌شده‌ها', 'Delete selected')}
              </button>
              <button
                type="button"
                className="admin-mini-btn"
                disabled={!!busy}
                onClick={() => queueAction({ action: 'reset_in_progress' }, 'reset_in_progress')}
              >
                {t('آزادسازی in_progress', 'Reset in-progress')}
              </button>
              <button
                type="button"
                className="admin-mini-btn"
                disabled={!!busy}
                onClick={() => queueAction({ action: 'drop_indexed' }, 'drop_indexed')}
              >
                {t('حذف دامنه‌های ایندکس‌شده', 'Drop indexed')}
              </button>
              <a className="admin-mini-btn" href={`/api/v1/admin/crawl/export?${encodeQuery({ format: 'csv', status: qStatus === 'all' ? undefined : qStatus, source: qSource === 'all' ? undefined : qSource, domain: qDomain || undefined, q: qText || undefined })}`}>
                {t('خروجی CSV', 'Export CSV')}
              </a>
              <a className="admin-mini-btn" href={`/api/v1/admin/crawl/export?${encodeQuery({ format: 'json', status: qStatus === 'all' ? undefined : qStatus, source: qSource === 'all' ? undefined : qSource, domain: qDomain || undefined, q: qText || undefined })}`} target="_blank" rel="noreferrer">
                JSON
              </a>
            </div>

            {queue && queue.items.length > 0 ? (
              <div className="admin-table-wrap">
                <table className="admin-table queue-table">
                  <thead>
                    <tr>
                      <th />
                      <th>{t('اولویت', 'Prio')}</th>
                      <th>{t('وضعیت', 'Status')}</th>
                      <th>{t('منبع', 'Source')}</th>
                      <th>{t('تلاش', 'Att')}</th>
                      <th>{t('دامنه / نشانی', 'Domain / URL')}</th>
                      <th>{t('عملیات', 'Actions')}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {queue.items.map((r) => (
                      <tr key={r.url} className={selected.has(r.url) ? 'selected' : ''}>
                        <td>
                          <input type="checkbox" checked={selected.has(r.url)} onChange={() => toggleSel(r.url)} />
                        </td>
                        <td>{r.priority.toFixed(0)}</td>
                        <td><span className={`admin-pill ${statusColor(r.status)}`}>{r.status}</span></td>
                        <td><code>{r.source}</code></td>
                        <td title={r.last_error || undefined}>{r.attempts}{r.last_error ? ' !' : ''}</td>
                        <td className="admin-url-cell">
                          <code>{r.domain}</code>
                          <a href={r.url} target="_blank" rel="noreferrer" title={r.url}>{r.url}</a>
                          {r.last_error && <small className="admin-err-text">{r.last_error}</small>}
                        </td>
                        <td className="admin-row-actions">
                          <button type="button" className="admin-mini-btn" disabled={r.status === 'in_progress' || !!busy} onClick={() => queueAction({ action: 'requeue', url: r.url }, 'requeue')}>
                            {t('بازگردانی', 'Requeue')}
                          </button>
                          <button type="button" className="admin-mini-btn" disabled={!!busy} onClick={() => queueAction({ action: 'boost', url: r.url, delta: 1000 }, 'boost')}>
                            +1000
                          </button>
                          <button type="button" className="admin-mini-btn danger" disabled={!!busy} onClick={() => queueAction({ action: 'delete', url: r.url }, 'delete')}>
                            {t('حذف', 'Delete')}
                          </button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : (
              <EmptyState title={t('ردیفی مطابق فیلتر پیدا نشد', 'No frontier rows match the filter')} />
            )}

            <div className="admin-pager">
              <button type="button" className="btn ghost" disabled={qOffset === 0} onClick={() => setQOffset(Math.max(0, qOffset - PAGE_SIZE))}>
                {t('قبلی', 'Previous')}
              </button>
              <span>
                {qOffset + 1}–{Math.min(qOffset + PAGE_SIZE, queue?.total ?? 0)} / {queue?.total ?? 0}
              </span>
              <button type="button" className="btn ghost" disabled={qOffset + PAGE_SIZE >= (queue?.total ?? 0)} onClick={() => setQOffset(qOffset + PAGE_SIZE)}>
                {t('بعدی', 'Next')}
              </button>
            </div>
          </section>
        )}

        {tab === 'controls' && showControls && draft && (
          <section className="admin-card admin-controls">
            <h2>{t('کنترل‌های خزنده', 'Crawler controls')}</h2>
            <p className="admin-muted">
              {t(
                'تغییرات در پایگاه داده ذخیره می‌شود و سرور زنده حداکثر تا ۱ ثانیه بعد آن را اعمال می‌کند.',
                'Changes are saved to the database and the live server applies them within 1 second.',
              )}
            </p>
            <div className="admin-form-grid">
              <label className="admin-toggle">
                <input type="checkbox" checked={draft.paused} onChange={(e) => setDraft({ ...draft, paused: e.target.checked })} />
                <span>
                  <strong>{t('توقف کامل خزش', 'Pause crawling')}</strong>
                  <small>{t('تیک‌های خودکار و پیشنهادها متوقف می‌شوند؛ تیک اجباری کار می‌کند.', 'Auto ticks and suggestions stop; force tick still works.')}</small>
                </span>
              </label>
              <label className="admin-toggle">
                <input type="checkbox" checked={draft.auto_enabled} onChange={(e) => setDraft({ ...draft, auto_enabled: e.target.checked })} />
                <span>
                  <strong>{t('خزندهٔ خودکار', 'Auto crawler')}</strong>
                  <small>{t('حلقهٔ پس‌زمینه هر چند ثانیه یک تیک می‌زند.', 'Background loop ticks every interval.')}</small>
                </span>
              </label>
              <label className="admin-toggle">
                <input type="checkbox" checked={draft.recrawl_enabled} onChange={(e) => setDraft({ ...draft, recrawl_enabled: e.target.checked })} />
                <span>
                  <strong>{t('چرخهٔ بازخزش', 'Recrawl rotation')}</strong>
                  <small>{t('صفحات قدیمی و سررسیدشده دوباره تازه می‌شوند.', 'Refresh stale/due pages.')}</small>
                </span>
              </label>
              <label className="admin-toggle">
                <input type="checkbox" checked={draft.follow_discovery} onChange={(e) => setDraft({ ...draft, follow_discovery: e.target.checked })} />
                <span>
                  <strong>{t('کشف لینک صفحه‌به‌صفحه', 'Follow discovery')}</strong>
                  <small>{t('هر صفحهٔ پذیرفته‌شده پیوندهای داخلی/خارجی را به صف می‌ریزد.', 'Accepted pages queue internal/external links.')}</small>
                </span>
              </label>
              <label className="admin-toggle">
                <input type="checkbox" checked={draft.discovery_enabled} onChange={(e) => setDraft({ ...draft, discovery_enabled: e.target.checked })} />
                <span>
                  <strong>{t('کشف از جست‌وجوی وب (بدون API)', 'Web search discovery (no API)')}</strong>
                  <small>{t('جست‌وجوی خودکار وب با کتابخانهٔ ddgs برای یافتن نشانی‌های تازهٔ فارسی و افزودن آن‌ها به صف با اولویت بالا؛ بدون کلید API.', 'Automatically search the public web via the keyless ddgs library and queue fresh Persian URLs at high priority; no API key required.')}</small>
                </span>
              </label>
              <label className="admin-toggle">
                <input type="checkbox" checked={draft.safe_search_forced} onChange={(e) => setDraft({ ...draft, safe_search_forced: e.target.checked })} />
                <span>
                  <strong>{t('جست‌وجوی ایمن اجباری برای همه', 'Force Safe Search for every user')}</strong>
                  <small>{t('اگر روشن باشد کاربر نمی‌تواند جست‌وجوی ایمن را خاموش کند؛ محتوای نامناسب و خشونت‌آمیز حذف و در پایگاه داده unsafe برچسب می‌خورد. اگر خاموش باشد هر کاربر خودش انتخاب می‌کند.', 'When on, users cannot disable Safe Search; adult/violent content is filtered and tagged unsafe in the database. When off, each user chooses.')}</small>
                </span>
              </label>
              <label>
                {t('فاصلهٔ تیک (ثانیه)', 'Tick interval (seconds)')}
                <input type="number" min={5} max={86400} value={draft.interval_secs} onChange={(e) => setDraft({ ...draft, interval_secs: Number(e.target.value) })} />
              </label>
              <label>
                {t('اندازهٔ دسته (۰ = کل استخر)', 'Batch size (0 = full pool)')}
                <input type="number" min={0} max={1024} value={draft.batch} onChange={(e) => setDraft({ ...draft, batch: Number(e.target.value) })} />
              </label>
              <label>
                {t('بازنویسی پنجره (۰ = خودکار)', 'Window override (0 = adaptive)')}
                <input type="number" min={0} max={4096} value={draft.window_override} onChange={(e) => setDraft({ ...draft, window_override: Number(e.target.value) })} />
              </label>
              <label>
                {t('سقف صف (۰ = پیش‌فرض)', 'Max pending (0 = default)')}
                <input type="number" min={0} value={draft.max_pending} onChange={(e) => setDraft({ ...draft, max_pending: Number(e.target.value) })} />
              </label>
              <label>
                {t('سقف کشف هر تیک (۰ = خاموش)', 'Discovery rows per tick (0 = off)')}
                <input type="number" min={0} value={draft.max_discovery_rows} onChange={(e) => setDraft({ ...draft, max_discovery_rows: Number(e.target.value) })} />
              </label>
              <label className="admin-wide">
                {t('فقط این دامنه‌ها (با کاما جدا کنید؛ خالی = همه)', 'Allow domains (comma separated; empty = all)')}
                <textarea rows={2} value={allowText} onChange={(e) => setAllowText(e.target.value)} placeholder="example.ir, news.example.ir" />
              </label>
              <label className="admin-wide">
                {t('دامنه‌های مسدود (با کاما جدا کنید)', 'Block domains (comma separated)')}
                <textarea rows={2} value={blockText} onChange={(e) => setBlockText(e.target.value)} placeholder="spam.example, bad.ir" />
              </label>
            </div>
            <h3 className="admin-subhead">{t('قابلیت‌های اختیاری هوش مصنوعی', 'Optional AI feature flags')}</h3>
            <p className="admin-muted">
              {t(
                'هر قابلیت را می‌توان بدون راه‌اندازی مجدد سرور روشن یا خاموش کرد؛ حالت «پیش‌فرض سرور» از پرچم راه‌اندازی/.env استفاده می‌کند. همهٔ عامل‌ها در صورت خاموش بودن با روش قطعی و بدون مدل کار می‌کنند.',
                'Each feature can be toggled live without restarting the server; “Server default” uses the startup flag/.env. When off, agents fall back to deterministic behavior without an LLM.',
              )}
            </p>
            <div className="admin-form-grid admin-flags-grid">
              {OPTIONAL_FLAGS.map((f) => (
                <label key={f.key} className="admin-flag-select">
                  <strong>{t(f.fa, f.en)}</strong>
                  <span className="admin-muted">{t(f.faHint, f.enHint)}</span>
                  <select
                    value={draft[f.key] === null || draft[f.key] === undefined ? 'default' : draft[f.key] ? 'on' : 'off'}
                    onChange={(e) => {
                      const v = e.target.value === 'default' ? null : e.target.value === 'on';
                      setDraft({ ...draft, [f.key]: v });
                    }}
                  >
                    <option value="default">{t('پیش‌فرض سرور', 'Server default')}</option>
                    <option value="on">{t('روشن (اجبار)', 'On (force)')}</option>
                    <option value="off">{t('خاموش (اجبار)', 'Off (force)')}</option>
                  </select>
                </label>
              ))}
            </div>
            <div className="admin-actions-row">
              <button type="button" className="btn primary" onClick={saveControls} disabled={busy === 'control'}>
                <Icon name="check" size={15} />
                {t('ذخیره و اعمال زنده', 'Save & apply live')}
              </button>
              <button
                type="button"
                className="btn ghost"
                onClick={() => {
                  setDraft(c);
                  setAllowText(c.allow_domains.join(', '));
                  setBlockText(c.block_domains.join(', '));
                }}
              >
                {t('بازگشت به مقادیر ذخیره‌شده', 'Revert')}
              </button>
            </div>
          </section>
        )}

        {tab === 'domains' && (
          <section className="admin-card">
            <h2>{t('دامنه‌ها و پاکسازی', 'Domains & purge')}</h2>
            <p className="admin-muted">
              {t(
                'خروجی صف یک دامنه را ببینید، بازخزش کنید یا کل دامنه را از صف و ایندکس حذف کنید.',
                'Inspect a domain’s frontier rows, requeue it, or remove the whole domain from the queue and index.',
              )}
            </p>
            <div className="admin-filter-row">
              <input
                placeholder={t('دامنه برای پاکسازی/بازخزش…', 'domain to purge/requeue…')}
                value={purgeDomain}
                onChange={(e) => setPurgeDomain(e.target.value)}
              />
              <button
                type="button"
                className="btn ghost"
                disabled={!!busy || !purgeDomain.trim()}
                onClick={() => queueAction({ action: 'requeue_domain', domain: purgeDomain }, 'requeue_domain')}
              >
                {t('بازخزش دامنه', 'Requeue domain')}
              </button>
              <button
                type="button"
                className="btn ghost"
                disabled={!!busy || !purgeDomain.trim()}
                onClick={() => queueAction({ action: 'delete_domain', domain: purgeDomain }, 'delete_domain')}
              >
                {t('حذف فقط از صف', 'Delete from queue')}
              </button>
              <button
                type="button"
                className="btn ghost danger"
                disabled={!!busy || !purgeDomain.trim()}
                onClick={() => purgeDomainAction(purgeDomain, false)}
              >
                {t('پاکسازی کامل (صف + ایندکس)', 'Purge queue + index')}
              </button>
            </div>
            <div className="admin-table-wrap">
              <table className="admin-table">
                <thead>
                  <tr>
                    <th>{t('دامنه', 'Domain')}</th>
                    <th>{t('واکنش‌ها', 'Fetches')}</th>
                    <th>{t('صفحه‌های نو', 'New pages')}</th>
                    <th>{t('رکود', 'Stale')}</th>
                    <th>{t('بهره‌وری', 'Productivity')}</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {status.domains.map((d) => (
                    <tr key={d.domain}>
                      <td><code>{d.domain}</code></td>
                      <td>{d.fetches}</td>
                      <td>{d.new_pages}</td>
                      <td>{d.stale_streak}</td>
                      <td>{d.productivity.toFixed(2)}</td>
                      <td className="admin-row-actions">
                        <button type="button" className="admin-mini-btn" onClick={() => { setPurgeDomain(d.domain); setQDomain(d.domain); setQOffset(0); setTab('queue'); }}>
                          {t('صف', 'Queue')}
                        </button>
                        <button type="button" className="admin-mini-btn" disabled={!!busy} onClick={() => queueAction({ action: 'requeue_domain', domain: d.domain, priority: 3000 }, 'requeue_domain')}>
                          {t('بازخزش', 'Requeue')}
                        </button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </section>
        )}

        {tab === 'audit' && (
          <section className="admin-grid two">
            <div className="admin-card">
              <h2>{t('گزارش رویدادهای مدیریتی', 'Admin audit log')}</h2>
              {status.audit.length === 0 ? (
                <EmptyState title={t('رویدادی ثبت نشده', 'No audit entries yet')} icon="clock" />
              ) : (
                <ul className="admin-audit-list">
                  {status.audit.map((a) => (
                    <li key={a.id}>
                      <div className="admin-audit-head">
                        <code>{a.actor}</code>
                        <strong>{a.action}</strong>
                        <span className="admin-muted">{fmtTime(a.ts)}</span>
                      </div>
                      <p>{a.detail}</p>
                    </li>
                  ))}
                </ul>
              )}
            </div>
            <div className="admin-card">
              <h2>{t('پیشنهادهای کاربران', 'User suggestions')}</h2>
              {status.suggestions.length === 0 ? (
                <EmptyState title={t('پیشنهادی نیست', 'No suggestions yet')} icon="message" />
              ) : (
                <ul className="admin-list">
                  {status.suggestions.map((s) => (
                    <li key={s.url}>
                      <div className="admin-list-main">
                        <span className={`admin-pill ${statusColor(s.status)}`}>{s.status}</span>
                        <code>{s.domain}</code>
                        <a href={s.url} target="_blank" rel="noreferrer" className="admin-url-link">{s.url}</a>
                      </div>
                      <span className="admin-muted">{fmtTime(s.created_at)}</span>
                    </li>
                  ))}
                </ul>
              )}
              <div className="admin-actions-row">
                <span className="admin-muted">
                  {t('یادگیری: واژگان', 'Learned vocabulary')} {status.vocabulary.toLocaleString()} ·{' '}
                  {t('پیوندها', 'edges')} {status.learned_edges.toLocaleString()} · {t('نشانی‌های دیده‌شده', 'seen URLs')}{' '}
                  {status.seen_urls.toLocaleString()}
                </span>
              </div>
            </div>
          </section>
        )}
      </main>
      <SiteFooter />
    </div>
  );
}
