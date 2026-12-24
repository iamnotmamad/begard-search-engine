import { useEffect, useState, type FormEvent, type ReactNode } from 'react';
import { jsonGet, jsonPost } from '../api';
import { useAuth, avatarColor } from '../auth';
import { Logo, PageHero, TopBar } from '../components';
import { Icon } from '../icons';
import { navigate } from '../router';
import { useAiEnabled } from '../ai';
import { pick, useSettings } from '../settings';
import type { Thread } from '../types';

function AuthShell({ title, subtitle, children }: { title: string; subtitle: string; children: ReactNode }) {
  return (
    <div className="auth-page">
      <header className="auth-top">
        <Logo small />
        <AuthSwitch />
      </header>
      <PageHero title={title} subtitle={subtitle} />
      <main className="auth-card">
        {children}
      </main>
    </div>
  );
}

function AuthSwitch() {
  const { lang } = useSettings();
  const path = window.location.pathname;
  const t = (f: string, e: string) => pick(lang, f, e);
  return (
    <div className="auth-switch">
      {path !== '/login' && (
        <a href="/login" onClick={(e) => { e.preventDefault(); navigate('/login'); }}>{t('ورود', 'Sign in')}</a>
      )}
      {path !== '/signup' && (
        <a className="btn primary sm" href="/signup" onClick={(e) => { e.preventDefault(); navigate('/signup'); }}>{t('ثبت‌نام', 'Create account')}</a>
      )}
    </div>
  );
}

export function LoginPage() {
  const { lang } = useSettings();
  const { refresh } = useAuth();
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  const t = (f: string, e: string) => pick(lang, f, e);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setErr('');
    setBusy(true);
    try {
      await jsonPost('/api/v1/auth/login', { username, password });
      await refresh();
      navigate('/');
    } catch (ex: any) {
      setErr(ex.message || t('ورود ناموفق بود.', 'Sign in failed.'));
    } finally {
      setBusy(false);
    }
  };

  return (
    <AuthShell title={t('ورود به حساب', 'Sign in')} subtitle={t('برای ذخیرهٔ گفتگوها و جستجوهای خود وارد شوید.', 'Sign in to keep your chats and searches.')}>
      <form className="auth-form" onSubmit={submit}>
        <label>
          <span>{t('نام کاربری', 'Username')}</span>
          <input dir="ltr" value={username} onChange={(e) => setUsername(e.target.value)} autoComplete="username" required />
        </label>
        <label>
          <span>{t('گذرواژه', 'Password')}</span>
          <input dir="ltr" type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="current-password" required />
        </label>
        {err && <p className="form-error">{err}</p>}
        <button type="submit" className="btn primary block" disabled={busy}>
          {busy ? t('در حال ورود…', 'Signing in…') : t('ورود', 'Sign in')}
        </button>
      </form>
      <p className="auth-foot">
        {t('حساب ندارید؟', 'New here?')}{' '}
        <a href="/signup" onClick={(e) => { e.preventDefault(); navigate('/signup'); }}>{t('ثبت‌نام کنید', 'Create an account')}</a>
      </p>
    </AuthShell>
  );
}

export function SignupPage() {
  const { lang } = useSettings();
  const { refresh } = useAuth();
  const [username, setUsername] = useState('');
  const [displayName, setDisplayName] = useState('');
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  const t = (f: string, e: string) => pick(lang, f, e);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setErr('');
    setBusy(true);
    try {
      await jsonPost('/api/v1/auth/signup', { username, display_name: displayName, email, password });
      await refresh();
      navigate('/');
    } catch (ex: any) {
      setErr(ex.message || t('ثبت‌نام ناموفق بود.', 'Sign up failed.'));
    } finally {
      setBusy(false);
    }
  };

  return (
    <AuthShell title={t('ساخت حساب', 'Create account')} subtitle={t('رایگان است و فقط یک نام کاربری و گذرواژه لازم دارد.', 'Free, and only needs a username and password.')}>
      <form className="auth-form" onSubmit={submit}>
        <label>
          <span>{t('نام کاربری', 'Username')}</span>
          <input dir="ltr" value={username} onChange={(e) => setUsername(e.target.value)} autoComplete="username" required />
        </label>
        <label>
          <span>{t('نام نمایشی', 'Display name')}</span>
          <input value={displayName} onChange={(e) => setDisplayName(e.target.value)} />
        </label>
        <label>
          <span>{t('ایمیل', 'Email')}</span>
          <input dir="ltr" type="email" value={email} onChange={(e) => setEmail(e.target.value)} autoComplete="email" />
        </label>
        <label>
          <span>{t('گذرواژه (حداقل ۸ نویسه)', 'Password (min. 8 characters)')}</span>
          <input dir="ltr" type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="new-password" required />
        </label>
        {err && <p className="form-error">{err}</p>}
        <button type="submit" className="btn primary block" disabled={busy}>
          {busy ? t('در حال ساخت…', 'Creating…') : t('ثبت‌نام', 'Create account')}
        </button>
      </form>
      <p className="auth-foot">
        {t('قبلاً حساب دارید؟', 'Already have an account?')}{' '}
        <a href="/login" onClick={(e) => { e.preventDefault(); navigate('/login'); }}>{t('وارد شوید', 'Sign in')}</a>
      </p>
    </AuthShell>
  );
}

export function AccountPage() {
  const { lang } = useSettings();
  const { me, loading, refresh, logout } = useAuth();
  const [displayName, setDisplayName] = useState('');
  const [email, setEmail] = useState('');
  const [saved, setSaved] = useState('');
  const [err, setErr] = useState('');
  const [threads, setThreads] = useState<Thread[]>([]);
  const t = (f: string, e: string) => pick(lang, f, e);

  useEffect(() => {
    if (me?.user) {
      setDisplayName(me.user.display_name);
      setEmail(me.user.email);
    }
  }, [me?.user?.id]);

  useEffect(() => {
    jsonGet<{ threads: Thread[] }>('/api/v1/ai/threads').then((d) => setThreads(d.threads || [])).catch(() => {});
  }, []);

  if (loading) {
    return (
      <div className="app-page">
        <TopBar />
        <main className="page-main"><p>{t('در حال بارگذاری…', 'Loading…')}</p></main>
      </div>
    );
  }

  if (!me?.user) {
    return (
      <div className="app-page">
        <TopBar />
        <main className="page-main narrow">
          <PageHero
            title={t('حساب کاربری', 'Account')}
            subtitle={t('برای دیدن حساب کاربری وارد شوید. گفتگوهای مهمان روی همین مرورگر ذخیره می‌شوند.', 'Sign in to view your account. Guest chats are kept in this browser.')}
          />
          <div className="row-actions">
            <button type="button" className="btn primary" onClick={() => navigate('/login')}>{t('ورود', 'Sign in')}</button>
            <button type="button" className="btn ghost" onClick={() => navigate('/signup')}>{t('ثبت‌نام', 'Create account')}</button>
          </div>
        </main>
      </div>
    );
  }

  const user = me.user;
  const save = async (e: FormEvent) => {
    e.preventDefault();
    setSaved('');
    setErr('');
    try {
      await jsonPost('/api/v1/auth/profile', { display_name: displayName, email });
      await refresh();
      setSaved(t('ذخیره شد.', 'Saved.'));
    } catch (ex: any) {
      setErr(ex.message || t('ذخیره ناموفق بود.', 'Could not save.'));
    }
  };

  return (
    <div className="app-page">
      <TopBar />
      <main className="page-main narrow account-main">
        <section className="account-head">
          <span className="avatar-lg" style={{ background: avatarColor(user.username) }}>
            {(user.display_name || user.username).slice(0, 1).toUpperCase()}
          </span>
          <div>
            <h1>{user.display_name}</h1>
            <p className="muted">@{user.username}</p>
          </div>
          <button type="button" className="btn ghost sm" onClick={async () => { await logout(); navigate('/'); }}>
            <Icon name="logout" size={15} /> {t('خروج', 'Sign out')}
          </button>
        </section>

        <section className="stat-grid">
          <div><strong>{me.stats.threads}</strong><span>{t('گفتگو', 'Chats')}</span></div>
          <div><strong>{me.stats.messages}</strong><span>{t('پیام', 'Messages')}</span></div>
          <div><strong>{me.stats.searches}</strong><span>{t('جستجو', 'Searches')}</span></div>
        </section>

        <section className="panel">
          <h2>{t('ویرایش حساب', 'Edit profile')}</h2>
          <form className="auth-form" onSubmit={save}>
            <label>
              <span>{t('نام نمایشی', 'Display name')}</span>
              <input value={displayName} onChange={(e) => setDisplayName(e.target.value)} />
            </label>
            <label>
              <span>{t('ایمیل', 'Email')}</span>
              <input dir="ltr" type="email" value={email} onChange={(e) => setEmail(e.target.value)} />
            </label>
            {err && <p className="form-error">{err}</p>}
            {saved && <p className="form-ok">{saved}</p>}
            <button type="submit" className="btn primary">{t('ذخیره', 'Save')}</button>
          </form>
        </section>

        {me.recent_searches.length > 0 && (
          <section className="panel">
            <h2>{t('جستجوهای اخیر', 'Recent searches')}</h2>
            <div className="chip-row">
              {me.recent_searches.map((s) => (
                <button type="button" key={s} className="chip" onClick={() => navigate(`/search?q=${encodeURIComponent(s)}`)}>{s}</button>
              ))}
            </div>
          </section>
        )}

        <section className="panel">
          <h2>{t('گفتگوهای من', 'My chats')}</h2>
          {threads.length === 0 ? <p className="muted">{t('هنوز گفتگویی ندارید.', 'No chats yet.')}</p> : (
            <div className="list-rows">
              {threads.slice(0, 12).map((th) => (
                <button type="button" key={th.id} className="list-row" onClick={() => navigate(`/ai?thread=${th.id}`)}>
                  <Icon name="message" size={15} />
                  <span>{th.title || t('گفتگوی بدون عنوان', 'Untitled chat')}</span>
                  <small>{th.message_count} {t('پیام', 'msgs')}</small>
                </button>
              ))}
            </div>
          )}
        </section>

      </main>
    </div>
  );
}

export function AboutPage() {
  const { lang } = useSettings();
  const aiEnabled = useAiEnabled();
  const t = (f: string, e: string) => pick(lang, f, e);
  const [stats, setStats] = useState<Record<string, any> | null>(null);
  const [ai, setAi] = useState<Record<string, any> | null>(null);
  useEffect(() => {
    jsonGet<Record<string, any>>('/api/v1/stats').then(setStats).catch(() => {});
    jsonGet<Record<string, any>>('/api/v1/ai/status').then(setAi).catch(() => {});
  }, []);
  return (
    <div className="app-page">
      <TopBar />
      <main className="page-main about-main">
        <PageHero
          title={t('دربارهٔ بگرد', 'About Begard')}
          subtitle={t(
            'بگرد یک موتور جستجوی فارسی‌محور و چندزبانه است: ایندکس محلی، رتبه‌بندی BM25F با لایه‌های معنایی، خزندهٔ خودکار و حالت هوش مصنوعی با پاسخ‌های مستند به منابع.',
            'Begard is a Persian-first multilingual search engine: a local index, BM25F ranking with semantic layers, an automatic crawler, and an AI Mode that answers from cited sources.',
          )}
        />
        <div className="about-grid">
          <section className="panel">
            <h2>{t('ایندکس', 'Index')}</h2>
            {stats ? (
              <ul className="kv">
                <li><span>{t('سند', 'Documents')}</span><strong>{stats.docs ?? stats.total_docs ?? '—'}</strong></li>
                <li><span>{t('دامنه', 'Domains')}</span><strong>{Array.isArray(stats.domains) ? stats.domains.length : (stats.domains ?? '—')}</strong></li>
                <li><span>{t('واژگان', 'Vocabulary')}</span><strong>{stats.vocabulary ?? stats.vocab ?? '—'}</strong></li>
                <li><span>{t('ارتباط‌ها', 'Learned edges')}</span><strong>{stats.edges ?? stats.learned_edges ?? '—'}</strong></li>
              </ul>
            ) : <p className="muted">{t('در حال دریافت…', 'Loading…')}</p>}
          </section>
          <section className="panel">
            <h2>{t('عامل هوش مصنوعی', 'AI agent')}</h2>
            {ai ? (
              <ul className="kv">
                <li><span>{t('مدل', 'Model')}</span><strong dir="ltr">{ai.config?.model || '—'}</strong></li>
                <li><span>{t('وضعیت', 'Enabled')}</span><strong>{ai.config?.enabled ? t('فعال', 'On') : t('غیرفعال', 'Off')}</strong></li>
                <li><span>{t('پاسخ‌های LLM', 'LLM answers')}</span><strong>{ai.status?.llm_ok ?? 0}</strong></li>
                <li><span>{t('پاسخ‌های جایگزین', 'Fallback answers')}</span><strong>{ai.status?.fallback ?? 0}</strong></li>
              </ul>
            ) : <p className="muted">{t('در حال دریافت…', 'Loading…')}</p>}
          </section>
        </div>
        <div className="row-actions">
          {aiEnabled && (
            <button type="button" className="btn primary" onClick={() => navigate('/ai')}><Icon name="sparkles" size={16} /> {t('رفتن به AI Mode', 'Open AI Mode')}</button>
          )}
          <a className="btn ghost" href="/api/v1/features" target="_blank" rel="noopener">{t('فهرست امکانات', 'Feature catalog')}</a>
          <a className="btn ghost" href="/health" target="_blank" rel="noopener">{t('وضعیت سرور', 'Health')}</a>
        </div>
      </main>
    </div>
  );
}
