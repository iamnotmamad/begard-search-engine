import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { Icon, LogoMark } from './icons';
import { stripMarkdown, renderMarkdown } from './markdown';
import { navigate } from './router';
import { pick, useSettings, type Lang } from './settings';
import { useAuth, avatarColor } from './auth';
import { useAiEnabled, useAiSortAvailable } from './ai';
import { jsonGet, encodeQuery } from './api';
import type { AiSource } from './types';
import { addHistory, clearLocalHistory, deleteServerHistory, fetchServerHistory, loadLocalHistory, mergeHistory, removeLocalHistory, saveLocalHistory } from './history';

export function Logo({ small = false }: { small?: boolean }) {
  return (
    <a className={`logo${small ? ' small' : ''}`} href="/" onClick={(e) => { e.preventDefault(); navigate('/'); }}>
      <LogoMark size={small ? 22 : 30} />
      <span>بگرد</span>
    </a>
  );
}

export function PageHero({
  title,
  subtitle,
  icon,
}: {
  title: string;
  subtitle?: string;
  icon?: ReactNode;
}) {
  return (
    <header className="page-hero">
      <div className="page-hero-mark" aria-hidden="true">
        {icon || <LogoMark size={44} />}
      </div>
      <h1>{title}</h1>
      {subtitle && <p>{subtitle}</p>}
    </header>
  );
}

export function Favicon({ domain, size = 18 }: { domain: string; size?: number }) {
  const [failed, setFailed] = useState(false);
  if (failed || !domain) {
    return (
      <span className="fav-fallback" style={{ width: size, height: size, fontSize: size * 0.55 }}>
        {domain.replace(/^www\./, '').slice(0, 1).toUpperCase()}
      </span>
    );
  }
  return (
    <img
      className="favicon"
      src={`/favicon/${encodeURIComponent(domain)}`}
      width={size}
      height={size}
      alt=""
      loading="lazy"
      referrerPolicy="no-referrer"
      onError={() => setFailed(true)}
    />
  );
}

export function Markdown({ md, className = '' }: { md: string; className?: string }) {
  return <div className={`md ${className}`} dangerouslySetInnerHTML={{ __html: renderMarkdown(md) }} />;
}

export function SourceChips({ sources, max = 6 }: { sources: AiSource[]; max?: number }) {
  if (!sources?.length) return null;
  return (
    <div className="source-chips">
      {sources.slice(0, max).map((s) => (
        <a
          key={`${s.index}-${s.url}`}
          className="source-chip"
          href={s.url}
          target="_blank"
          rel="noopener noreferrer"
          title={s.title}
        >
          <Favicon domain={s.domain} size={15} />
          <span>{s.domain.replace(/^www\./, '')}</span>
          <span className="source-num">{s.index}</span>
        </a>
      ))}
    </div>
  );
}

export function SourceCards({ sources, lang }: { sources: AiSource[]; lang: Lang }) {
  if (!sources?.length) return null;
  return (
    <div className="source-cards">
      {sources.slice(0, 6).map((s) => (
        <a className="source-card" href={s.url} target="_blank" rel="noopener noreferrer" key={`${s.index}-${s.url}`}>
          <div className="source-card-head">
            <Favicon domain={s.domain} size={16} />
            <span>{s.domain.replace(/^www\./, '')}</span>
            <span className="source-index">{s.index}</span>
          </div>
          <strong>{s.title}</strong>
          <p>{s.snippet}</p>
        </a>
      ))}
    </div>
  );
}

export function SearchBox({
  initial = '',
  compact = false,
  autoFocus = false,
  onSubmit,
}: {
  initial?: string;
  compact?: boolean;
  autoFocus?: boolean;
  onSubmit?: (q: string) => void;
}) {
  const { lang, dir } = useSettings();
  const aiEnabled = useAiEnabled();
  const [q, setQ] = useState(initial);
  const [sugs, setSugs] = useState<string[]>([]);
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(-1);
  const [focused, setFocused] = useState(false);
  const [history, setHistory] = useState<string[]>(() => loadLocalHistory());
  const inputRef = useRef<HTMLInputElement>(null);
  const boxRef = useRef<HTMLDivElement>(null);

  useEffect(() => setQ(initial), [initial]);

  // Keep local history in sync and merge the server-side history once on mount.
  useEffect(() => {
    let alive = true;
    const refreshLocal = () => setHistory(loadLocalHistory());
    window.addEventListener('begard:history', refreshLocal);
    fetchServerHistory().then((items) => {
      if (!alive) return;
      const merged = mergeHistory(loadLocalHistory(), items);
      saveLocalHistory(merged);
      setHistory(merged);
    });
    return () => {
      alive = false;
      window.removeEventListener('begard:history', refreshLocal);
    };
  }, []);

  useEffect(() => {
    if (!autoFocus) return;
    const id = window.setTimeout(() => inputRef.current?.focus(), 60);
    return () => window.clearTimeout(id);
  }, [autoFocus]);

  useEffect(() => {
    const text = q.trim();
    if (!text) {
      setSugs([]);
      setOpen(false);
      return;
    }
    const ctrl = new AbortController();
    const id = window.setTimeout(async () => {
      try {
        const list = await jsonGet<string[]>(`/api/v1/suggest?${encodeQuery({ q: text })}`);
        if (!ctrl.signal.aborted) {
          setSugs(list.slice(0, 7));
          setOpen(list.length > 0);
          setActive(-1);
        }
      } catch {
        /* ignore */
      }
    }, 130);
    return () => {
      window.clearTimeout(id);
      ctrl.abort();
    };
  }, [q]);

  useEffect(() => {
    const onDocClick = (e: MouseEvent) => {
      if (boxRef.current && !boxRef.current.contains(e.target as Node)) {
        setOpen(false);
        setFocused(false);
      }
    };
    document.addEventListener('mousedown', onDocClick);
    return () => document.removeEventListener('mousedown', onDocClick);
  }, []);

  const goSearch = (value: string) => {
    const text = value.trim();
    if (!text) return;
    addHistory(text);
    setOpen(false);
    setFocused(false);
    if (onSubmit) onSubmit(text);
    else navigate(`/search?${encodeQuery({ q: text })}`);
  };
  const goAi = () => {
    const text = q.trim();
    navigate(text ? `/ai?${encodeQuery({ q: text })}` : '/ai');
  };
  const onSubmitForm = (e: FormEvent) => {
    e.preventDefault();
    if (active >= 0 && sugs[active]) goSearch(sugs[active]);
    else goSearch(q);
  };

  const trimmedQ = q.trim();
  const historyItems = (
    trimmedQ
      ? history.filter((h) => h.toLowerCase().includes(trimmedQ.toLowerCase()) && !sugs.includes(h))
      : history
  ).slice(0, trimmedQ ? 4 : 8);
  const showSuggestions = open && sugs.length > 0;
  const showHistory = focused && historyItems.length > 0;
  const showPanel = showSuggestions || showHistory;

  const removeItem = (item: string) => {
    removeLocalHistory(item);
    setHistory(loadLocalHistory());
    void deleteServerHistory(item);
  };
  const clearAll = () => {
    clearLocalHistory();
    setHistory([]);
    setFocused(false);
    setOpen(false);
    void deleteServerHistory();
  };

  return (
    <div className={`search-wrap${compact ? ' compact' : ''}`} ref={boxRef}>
      <form className="search-box" onSubmit={onSubmitForm} role="search">
        <span className="search-leading"><Icon name="search" size={compact ? 17 : 20} /></span>
        <input
          ref={inputRef}
          value={q}
          onChange={(e) => setQ(e.target.value)}
          onFocus={() => {
            setFocused(true);
            if (q.trim() && sugs.length > 0) setOpen(true);
          }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowDown') {
              e.preventDefault();
              setActive((a) => Math.min(a + 1, sugs.length - 1));
            } else if (e.key === 'ArrowUp') {
              e.preventDefault();
              setActive((a) => Math.max(a - 1, -1));
            } else if (e.key === 'Escape') setOpen(false);
          }}
          placeholder={pick(lang, 'جستجو در وب یا پرسش از هوش مصنوعی…', 'Search the web or ask AI…')}
          aria-label={pick(lang, 'جستجو', 'Search')}
          dir={dir}
          autoComplete="off"
        />
        {q && (
          <button type="button" className="search-clear" onClick={() => { setQ(''); setSugs([]); setOpen(false); inputRef.current?.focus(); }} aria-label={pick(lang, 'پاک کردن', 'Clear')}>
            <Icon name="close" size={15} />
          </button>
        )}
        {aiEnabled && (
          <button type="button" className="ai-pill" onClick={goAi} title={pick(lang, 'حالت هوش مصنوعی', 'AI Mode')}>
            <Icon name="sparkles" size={14} />
            <span>AI</span>
          </button>
        )}
        <button type="submit" className="search-submit" aria-label={pick(lang, 'جستجو', 'Search')}>
          {pick(lang, 'جستجو', 'Search')}
        </button>
      </form>
      {showPanel && (
        <div className="suggest-list history-panel" role="listbox">
          {showHistory && (
            <>
              <div className="history-head">
                <span>
                  <Icon name="clock" size={14} />
                  {pick(lang, 'تاریخچهٔ جستجو', 'Search history')}
                </span>
                <button type="button" onMouseDown={(e) => e.preventDefault()} onClick={clearAll}>
                  {pick(lang, 'پاک کردن همه', 'Clear all')}
                </button>
              </div>
              <ul className="history-list">
                {historyItems.map((item) => (
                  <li key={item} className="history-row">
                    <button
                      type="button"
                      className="history-go"
                      onMouseDown={(e) => e.preventDefault()}
                      onClick={() => goSearch(item)}
                    >
                      <Icon name="clock" size={15} />
                      <span>{item}</span>
                    </button>
                    <button
                      type="button"
                      className="history-remove"
                      aria-label={pick(lang, 'حذف از تاریخچه', 'Remove from history')}
                      title={pick(lang, 'حذف از تاریخچه', 'Remove from history')}
                      onMouseDown={(e) => e.preventDefault()}
                      onClick={(e) => {
                        e.stopPropagation();
                        removeItem(item);
                        inputRef.current?.focus();
                      }}
                    >
                      <Icon name="close" size={13} />
                    </button>
                  </li>
                ))}
              </ul>
            </>
          )}
          {showHistory && showSuggestions && <div className="history-sep" />}
          {showSuggestions && (
            <ul className="history-list" role="listbox">
              {sugs.map((s, idx) => (
                <li key={s} role="option" aria-selected={idx === active}>
                  <button
                    type="button"
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={() => goSearch(s)}
                    className={idx === active ? 'active' : ''}
                    style={{ width: '100%' }}
                  >
                    <Icon name="search" size={15} />
                    <span>{s}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </div>
  );
}

export function AccountMenu() {
  const { me, logout } = useAuth();
  const { lang, openSettings, prefs, setPref } = useSettings();
  const aiEnabled = useAiEnabled();
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const onDoc = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener('mousedown', onDoc);
    return () => document.removeEventListener('mousedown', onDoc);
  }, []);

  const user = me?.user;
  const initial = (user?.display_name || user?.username || '?').slice(0, 1).toUpperCase();
  const t = (f: string, e: string) => pick(lang, f, e);

  return (
    <div className="menu-wrap" ref={ref}>
      <button
        type="button"
        className="icon-btn"
        onClick={() => setOpen((v) => !v)}
        aria-label={t('حساب کاربری', 'Account')}
        aria-expanded={open}
      >
        {user ? (
          <span className="avatar-mini" style={{ background: avatarColor(user.username) }}>{initial}</span>
        ) : (
          <Icon name="user" size={19} />
        )}
      </button>
      {open && (
        <div className="menu-pop" role="menu">
          {user ? (
            <div className="menu-user">
              <span className="avatar-mini" style={{ background: avatarColor(user.username) }}>{initial}</span>
              <div>
                <strong>{user.display_name}</strong>
                <small>@{user.username}</small>
              </div>
            </div>
          ) : (
            <div className="menu-user guest">
              <Icon name="user" size={18} />
              <div>
                <strong>{t('مهمان', 'Guest')}</strong>
                <small>{t('برای ذخیرهٔ گفتگوها وارد شوید', 'Sign in to save chats')}</small>
              </div>
            </div>
          )}
          {user && (
            <a className="menu-item" href="/account" onClick={(e) => { e.preventDefault(); setOpen(false); navigate('/account'); }} role="menuitem">
              <Icon name="user" size={16} /> {t('حساب من', 'My account')}
            </a>
          )}
          {aiEnabled && (
            <a className="menu-item" href="/ai" onClick={(e) => { e.preventDefault(); setOpen(false); navigate('/ai'); }} role="menuitem">
              <Icon name="sparkles" size={16} /> {t('حالت هوش مصنوعی', 'AI Mode')}
            </a>
          )}
          <button type="button" className="menu-item" role="menuitem" onClick={() => { setOpen(false); openSettings(); }}>
            <Icon name="settings" size={16} /> {t('تنظیمات', 'Settings')}
          </button>
          <button type="button" className="menu-item" role="menuitem" onClick={() => setPref('theme', prefs.theme === 'dark' ? 'light' : 'dark')}>
            <Icon name={prefs.theme === 'dark' ? 'sun' : 'moon'} size={16} />
            {prefs.theme === 'dark' ? t('پوستهٔ روشن', 'Light theme') : t('پوستهٔ تیره', 'Dark theme')}
          </button>
          <div className="menu-sep" />
          {user ? (
            <button type="button" className="menu-item danger" role="menuitem" onClick={async () => { setOpen(false); await logout(); navigate('/'); }}>
              <Icon name="logout" size={16} /> {t('خروج', 'Sign out')}
            </button>
          ) : (
            <>
              <a className="menu-item" href="/login" onClick={(e) => { e.preventDefault(); setOpen(false); navigate('/login'); }} role="menuitem">
                <Icon name="user" size={16} /> {t('ورود', 'Sign in')}
              </a>
              <a className="menu-item" href="/signup" onClick={(e) => { e.preventDefault(); setOpen(false); navigate('/signup'); }} role="menuitem">
                <Icon name="plus" size={16} /> {t('ثبت‌نام', 'Create account')}
              </a>
            </>
          )}
        </div>
      )}
    </div>
  );
}

export function TopBar({ query = '', compactSearch = false }: { query?: string; compactSearch?: boolean }) {
  const { lang, openSettings, prefs, setPref } = useSettings();
  const aiSortAvailable = useAiSortAvailable();
  return (
    <header className="topbar">
      <div className="topbar-inner">
        <Logo small />
        <div className="topbar-search">
          <SearchBox initial={query} compact={compactSearch} />
        </div>
        <div className="topbar-actions">
          {aiSortAvailable && (
            <button
              type="button"
              className={`ai-sort-toggle${prefs.aiSort ? ' active' : ''}`}
              onClick={() => setPref('aiSort', !prefs.aiSort)}
              aria-pressed={prefs.aiSort}
              aria-label={pick(lang, 'مرتب‌سازی هوش مصنوعی', 'AI sorting')}
              title={pick(
                lang,
                prefs.aiSort
                  ? 'مرتب‌سازی هوش مصنوعی روشن است (کلیک برای خاموش کردن)'
                  : 'مرتب‌سازی هوش مصنوعی خاموش است (کلیک برای روشن کردن)',
                prefs.aiSort
                  ? 'AI sorting is on (click to turn off)'
                  : 'AI sorting is off (click to turn on)',
              )}
            >
              <Icon name="sparkles" size={15} />
              <span>{pick(lang, 'مرتب‌سازی AI', 'AI sorting')}</span>
              <i className={`ai-sort-dot${prefs.aiSort ? ' on' : ''}`} aria-hidden="true" />
            </button>
          )}
          <button type="button" className="icon-btn" onClick={openSettings} aria-label={pick(lang, 'تنظیمات', 'Settings')} title={pick(lang, 'تنظیمات', 'Settings')}>
            <Icon name="settings" size={19} />
          </button>
          <AccountMenu />
        </div>
      </div>
    </header>
  );
}

export function SiteFooter() {
  const { lang } = useSettings();
  const { me } = useAuth();
  const t = (f: string, e: string) => pick(lang, f, e);
  return (
    <footer className="home-footer site-footer">
      <button type="button" className="quiet-link" onClick={() => navigate('/about')}>{t('درباره و آمار', 'About & stats')}</button>
      <span className="dot" />
      <a className="quiet-link" href="/api/v1/features">{t('امکانات', 'Features')}</a>
      <span className="dot" />
      <button type="button" className="quiet-link" onClick={() => navigate('/suggest-site')}>{t('پیشنهاد سایت', 'Suggest a site')}</button>
      {me?.user ? (
        <>
          <span className="dot" />
          <button type="button" className="quiet-link" onClick={() => navigate('/account')}>{t('حساب من', 'My account')}</button>
        </>
      ) : null}
    </footer>
  );
}

export function Spinner({ label }: { label?: string }) {
  return (
    <div className="loading-row" role="status">
      <span className="spinner" />
      {label && <span>{label}</span>}
    </div>
  );
}

export function Modal({ open, onClose, title, children, wide = false }: { open: boolean; onClose: () => void; title: ReactNode; children: ReactNode; wide?: boolean }) {
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onClose();
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, onClose]);
  if (!open) return null;
  return (
    <div className="modal-root" role="dialog" aria-modal="true">
      <div className="modal-backdrop" onClick={onClose} />
      <div className={`modal${wide ? ' wide' : ''}`}>
        <header className="modal-head">
          <h3>{title}</h3>
          <button type="button" className="icon-btn" onClick={onClose} aria-label="بستن"><Icon name="close" size={17} /></button>
        </header>
        <div className="modal-body">{children}</div>
      </div>
    </div>
  );
}

export function EmptyState({ title, hint, icon = 'search' }: { title: string; hint?: string; icon?: Parameters<typeof Icon>[0]['name'] }) {
  return (
    <div className="empty-state">
      <Icon name={icon} size={30} />
      <strong>{title}</strong>
      {hint && <p>{hint}</p>}
    </div>
  );
}

export function plainSnippet(snippetHtml: string): string {
  return stripMarkdown(snippetHtml.replace(/<[^>]+>/g, ''), 260);
}
