import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react';
import { jsonGet, jsonPost } from '../api';
import { Favicon, PageHero, TopBar } from '../components';
import { Icon } from '../icons';
import { navigate } from '../router';
import { useAuth } from '../auth';
import { pick, useSettings } from '../settings';

interface SuggestOut {
  ok: boolean;
  queued: string[];
  domains: string[];
  priority: number;
  message: string;
}

interface SuggestedItem {
  url: string;
  domain: string;
  created_at: number;
  status: string;
  attempts: number;
}

interface SuggestListOut {
  ok: boolean;
  items: SuggestedItem[];
  auto_crawl: boolean;
  queue?: { pending: number; in_progress: number; crawled: number; failed: number };
}

export function SuggestSitePage() {
  const { lang } = useSettings();
  const { me, loading } = useAuth();
  const [message, setMessage] = useState('');
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<SuggestOut | null>(null);
  const [items, setItems] = useState<SuggestedItem[]>([]);
  const [autoCrawl, setAutoCrawl] = useState(true);
  const refreshRef = useRef<number | null>(null);
  const t = (f: string, e: string) => pick(lang, f, e);

  const signedIn = Boolean(me?.user);

  const loadList = useCallback(async () => {
    if (!signedIn) return;
    try {
      const d = await jsonGet<SuggestListOut>('/api/v1/suggest-site');
      setItems(d.items || []);
      setAutoCrawl(d.auto_crawl !== false);
    } catch {
      /* ignore polling errors */
    }
  }, [signedIn]);

  useEffect(() => {
    void loadList();
    const id = window.setInterval(() => void loadList(), 4000);
    return () => {
      window.clearInterval(id);
      if (refreshRef.current) window.clearTimeout(refreshRef.current);
    };
  }, [loadList]);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!message.trim() || sending) return;
    setSending(true);
    setError(null);
    setDone(null);
    try {
      const out = await jsonPost<SuggestOut>('/api/v1/suggest-site', { message });
      setDone(out);
      setMessage('');
      await loadList();
      // Refresh again shortly after the immediate crawl agent kick finishes.
      refreshRef.current = window.setTimeout(() => void loadList(), 2500);
    } catch (err: any) {
      setError(err?.message || t('ارسال پیام انجام نشد.', 'Could not send the message.'));
    } finally {
      setSending(false);
    }
  };

  const statusLabel = (s: string) => {
    if (s === 'crawled') return t('خزش شد', 'Crawled');
    if (s === 'failed') return t('ناموفق', 'Failed');
    if (s === 'in_progress') return t('در حال خزش', 'Crawling…');
    if (s === 'queued' || s === 'pending') return t('در صف خزش', 'Queued');
    return s;
  };
  const statusClass = (s: string) => {
    if (s === 'crawled') return 'is-done';
    if (s === 'failed') return 'is-failed';
    if (s === 'in_progress') return 'is-live';
    return 'is-queued';
  };

  return (
    <div className="app-page suggest-page">
      <TopBar compactSearch />
      <main className="suggest-main">
        <PageHero
          icon={<Icon name="globe" size={32} />}
          title={t('پیشنهاد سایت به ایجنت خزش', 'Suggest a site to the crawl agent')}
          subtitle={t(
            'نشانی سایت یا صفحه‌ای را که می‌خواهید در ایندکس بگرد بیاید بنویسید. ایجنت خزش بلافاصله آن را پردازش می‌کند و وضعیتش را همین‌جا می‌بینید.',
            'Send the address of a site or page you want indexed. The crawl agent processes it immediately and you can follow its status here.',
          )}
        />
        <section className="suggest-card">
          {loading ? (
            <p className="suggest-muted">{t('در حال بررسی ورود…', 'Checking your account…')}</p>
          ) : !signedIn ? (
            <div className="suggest-login">
              <Icon name="user" size={26} />
              <h2>{t('برای پیشنهاد سایت وارد شوید', 'Sign in to suggest a site')}</h2>
              <p>{t('این امکان فقط برای کاربران وارد‌شده فعال است.', 'This feature is available to signed-in users only.')}</p>
              <div className="suggest-actions">
                <button type="button" className="btn primary" onClick={() => navigate('/login')}>
                  {t('ورود به حساب', 'Sign in')}
                </button>
                <button type="button" className="btn ghost" onClick={() => navigate('/signup')}>
                  {t('ساخت حساب', 'Create account')}
                </button>
              </div>
            </div>
          ) : (
            <>
              {!autoCrawl && (
                <p className="suggest-error" role="alert">
                  {t(
                    'خزندهٔ خودکار خاموش است؛ پیشنهاد شما در صف می‌ماند تا سرور با حالت عادی اجرا شود.',
                    'Auto-crawl is off; your suggestion stays queued until the server runs with auto-crawl enabled.',
                  )}
                </p>
              )}
              <form className="suggest-form" onSubmit={submit}>
                <label htmlFor="suggest-message">{t('پیام شما', 'Your message')}</label>
                <textarea
                  id="suggest-message"
                  rows={5}
                  value={message}
                  onChange={(e) => setMessage(e.target.value)}
                  placeholder={t(
                    'مثلاً: لطفاً این سایت را خزش کن https://example.ir یا example.ir/page',
                    'e.g. Please crawl this site: https://example.ir or example.ir/page',
                  )}
                />
                <div className="suggest-actions">
                  <button type="submit" className="btn primary" disabled={sending || !message.trim()}>
                    <Icon name="send" size={16} />
                    {sending ? t('در حال ارسال…', 'Sending…') : t('ارسال به ایجنت خزش', 'Send to crawl agent')}
                  </button>
                  <button type="button" className="btn ghost" onClick={() => navigate('/')}>
                    {t('بازگشت به جستجو', 'Back to search')}
                  </button>
                </div>
                {error && <p className="suggest-error" role="alert">{error}</p>}
                {done && (
                  <div className="suggest-ok" role="status">
                    <strong>{t('پیام شما دریافت شد و به صف خزش اضافه شد.', 'Your message was received and queued for crawling.')}</strong>
                    <ul>
                      {done.queued.map((u) => (
                        <li key={u}><a href={u} target="_blank" rel="noopener noreferrer">{u}</a></li>
                      ))}
                    </ul>
                    <span>{t('ایجنت خزش همین حالا پردازش را شروع می‌کند؛ وضعیت را در فهرست پایین ببینید.', 'The crawl agent starts right away — follow its status in the list below.')}</span>
                  </div>
                )}
              </form>

              {items.length > 0 && (
                <div className="suggest-history">
                  <div className="suggest-history-head">
                    <Icon name="clock" size={15} />
                    <strong>{t('پیشنهادهای اخیر شما', 'Your recent suggestions')}</strong>
                    <button type="button" className="text-btn" onClick={() => void loadList()}>
                      {t('به‌روزرسانی', 'Refresh')}
                    </button>
                  </div>
                  <ul className="suggest-list-rows">
                    {items.map((item) => (
                      <li key={item.url} className="suggest-row">
                        <Favicon domain={item.domain} size={18} />
                        <span className="suggest-row-text">
                          <strong>{item.domain.replace(/^www\./, '')}</strong>
                          <a href={item.url} target="_blank" rel="noopener noreferrer">{item.url}</a>
                        </span>
                        <span className={`suggest-status ${statusClass(item.status)}`}>{statusLabel(item.status)}</span>
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </>
          )}
        </section>
      </main>
    </div>
  );
}
