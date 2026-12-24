import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from 'react';
import { Icon } from './icons';
import { useAiSortAvailable, useSafeSearchForced } from './ai';
import { navigate } from './router';

export type Lang = 'fa' | 'en';
export type ThemePref = 'system' | 'light' | 'dark';
export type LangPref = 'fa' | 'en';
export type FontSize = 'sm' | 'md' | 'lg';
export type Density = 'comfortable' | 'compact';
export type Accent = 'indigo' | 'blue' | 'rose' | 'emerald';
export type AiStyle = 'concise' | 'balanced' | 'detailed';

export interface Prefs {
  theme: ThemePref;
  language: LangPref;
  fontSize: FontSize;
  density: Density;
  animations: boolean;
  accent: Accent;
  aiOverview: boolean;
  aiStyles: boolean;
  resultDates: boolean;
  safeSpacing: boolean;
  aiStyle: AiStyle;
  aiSort: boolean;
  safeSearch: boolean;
}

export const defaultPrefs: Prefs = {
  theme: 'system',
  language: 'fa',
  fontSize: 'md',
  density: 'comfortable',
  animations: true,
  accent: 'indigo',
  aiOverview: true,
  aiStyles: true,
  resultDates: true,
  safeSpacing: false,
  aiStyle: 'balanced',
  aiSort: false,
  safeSearch: true,
};

const STORAGE_KEY = 'begard_prefs_v1';

function loadPrefs(): Prefs {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return defaultPrefs;
    const parsed = JSON.parse(raw);
    const merged = { ...defaultPrefs, ...(parsed && typeof parsed === 'object' ? parsed : {}) };
    // Legacy "auto" flipped the layout from the query language; the site now
    // keeps a fixed direction, so old values fall back to Persian/RTL.
    if (!merged.language || merged.language === 'auto') merged.language = 'fa';
    if (!['indigo', 'blue', 'rose', 'emerald'].includes(merged.accent)) merged.accent = 'indigo';
    return merged;
  } catch {
    return defaultPrefs;
  }
}

interface SettingsCtx {
  prefs: Prefs;
  setPref: <K extends keyof Prefs>(key: K, value: Prefs[K]) => void;
  resetPrefs: () => void;
  lang: Lang;
  dir: 'rtl' | 'ltr';
  setPageLang: (l: Lang | null) => void;
  openSettings: () => void;
  closeSettings: () => void;
  settingsOpen: boolean;
}

const Ctx = createContext<SettingsCtx | null>(null);

export function browserLang(): Lang {
  try {
    return (navigator.language || '').toLowerCase().startsWith('fa') ? 'fa' : 'en';
  } catch {
    return 'fa';
  }
}

export function detectLang(text: string): Lang {
  return /[\u0600-\u06FF]/.test(text) ? 'fa' : 'en';
}

export function pick(lang: Lang, fa: string, en: string): string {
  return lang === 'fa' ? fa : en;
}

export function SettingsProvider({ children }: { children: ReactNode }) {
  const [prefs, setPrefs] = useState<Prefs>(loadPrefs);
  const [settingsOpen, setSettingsOpen] = useState(false);

  // The site keeps its fixed Persian/RTL direction. Only an explicit
  // "English" preference switches to LTR; queries never flip the layout.
  const effectiveLang: Lang = prefs.language === 'en' ? 'en' : 'fa';
  const dir: 'rtl' | 'ltr' = effectiveLang === 'fa' ? 'rtl' : 'ltr';

  useEffect(() => {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(prefs));
    } catch {
      /* ignore */
    }
    const root = document.documentElement;
    root.setAttribute('data-theme-pref', prefs.theme);
    root.setAttribute('data-font', prefs.fontSize);
    root.setAttribute('data-density', prefs.density);
    root.setAttribute('data-accent', prefs.accent);
    root.setAttribute('data-motion', prefs.animations ? 'on' : 'off');
    root.setAttribute('data-spacing', prefs.safeSpacing ? 'airy' : 'normal');
    const resolveTheme = () => {
      const dark =
        prefs.theme === 'dark' ||
        (prefs.theme === 'system' && window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches);
      root.setAttribute('data-theme', dark ? 'dark' : 'light');
    };
    resolveTheme();
    let mq: MediaQueryList | null = null;
    const onChange = () => resolveTheme();
    if (prefs.theme === 'system' && window.matchMedia) {
      mq = window.matchMedia('(prefers-color-scheme: dark)');
      mq.addEventListener?.('change', onChange);
    }
    return () => mq?.removeEventListener?.('change', onChange);
  }, [prefs]);

  useEffect(() => {
    const root = document.documentElement;
    root.setAttribute('dir', dir);
    root.setAttribute('lang', effectiveLang);
  }, [dir, effectiveLang]);

  const setPref = useCallback(<K extends keyof Prefs>(key: K, value: Prefs[K]) => {
    setPrefs((p) => ({ ...p, [key]: value }));
  }, []);

  const resetPrefs = useCallback(() => setPrefs(defaultPrefs), []);
  const openSettings = useCallback(() => setSettingsOpen(true), []);
  const closeSettings = useCallback(() => setSettingsOpen(false), []);

  const value = useMemo<SettingsCtx>(
    () => ({
      prefs,
      setPref,
      resetPrefs,
      lang: effectiveLang,
      dir,
      setPageLang: () => {},
      openSettings,
      closeSettings,
      settingsOpen,
    }),
    [prefs, setPref, resetPrefs, effectiveLang, dir, openSettings, closeSettings, settingsOpen],
  );

  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useSettings(): SettingsCtx {
  const ctx = useContext(Ctx);
  if (!ctx) throw new Error('useSettings outside provider');
  return ctx;
}

function Segmented<T extends string>({
  value,
  options,
  onChange,
}: {
  value: T;
  options: { value: T; label: string; icon?: Parameters<typeof Icon>[0]['name'] }[];
  onChange: (v: T) => void;
}) {
  return (
    <div className="segmented" role="group">
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          className={`seg-btn${value === o.value ? ' active' : ''}`}
          onClick={() => onChange(o.value)}
          aria-pressed={value === o.value}
        >
          {o.icon && <Icon name={o.icon} size={15} />}
          <span>{o.label}</span>
        </button>
      ))}
    </div>
  );
}

const accents: { value: Accent; labelFa: string; labelEn: string; color: string }[] = [
  { value: 'indigo', labelFa: 'نیلی', labelEn: 'Indigo', color: '#5b54d6' },
  { value: 'blue', labelFa: 'آبی', labelEn: 'Blue', color: '#2f78c9' },
  { value: 'rose', labelFa: 'گلبهی', labelEn: 'Rose', color: '#c2587a' },
  { value: 'emerald', labelFa: 'زمردی', labelEn: 'Emerald', color: '#2f8f6f' },
];

export function SettingsPanel() {
  const { prefs, setPref, resetPrefs, lang, settingsOpen, closeSettings } = useSettings();
  const aiSortAvailable = useAiSortAvailable();
  const safeSearchForced = useSafeSearchForced();
  const [site, setSite] = useState('');
  const [flang, setFlang] = useState('');
  const [topic, setTopic] = useState('');
  const [after, setAfter] = useState('');
  const [before, setBefore] = useState('');

  useEffect(() => {
    if (settingsOpen) {
      const q = new URLSearchParams(window.location.search).get('q') || '';
      const get = (op: string) => {
        const m = new RegExp(`(?:^|\\s)${op}:([^\\s]+)`).exec(q);
        return m ? m[1] : '';
      };
      setSite(get('site') || get('domain'));
      setFlang(get('lang'));
      setTopic(get('topic') || get('cat'));
      setAfter(get('after') || get('since'));
      setBefore(get('before') || get('until'));
    }
  }, [settingsOpen]);

  useEffect(() => {
    if (!settingsOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') closeSettings();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [settingsOpen, closeSettings]);

  if (!settingsOpen) return null;

  const applyFilters = () => {
    let q = new URLSearchParams(window.location.search).get('q') || '';
    // remove previous operator filters
    q = q
      .replace(/(?:^|\s)(site|domain|lang|topic|cat|after|since|before|until):[^\s]+/g, ' ')
      .replace(/\s+/g, ' ')
      .trim();
    const ops: string[] = [];
    if (site.trim()) ops.push(`site:${site.trim()}`);
    if (flang) ops.push(`lang:${flang}`);
    if (topic.trim()) ops.push(`topic:${topic.trim()}`);
    if (after) ops.push(`after:${after}`);
    if (before) ops.push(`before:${before}`);
    const next = [q, ...ops].filter(Boolean).join(' ');
    navigate(`/search?${new URLSearchParams({ q: next }).toString()}`);
    closeSettings();
  };

  const fa = lang === 'fa';
  const t = (f: string, e: string) => (fa ? f : e);

  return (
    <div className="drawer-root" role="presentation">
      <div className="drawer-backdrop" onClick={closeSettings} />
      <aside className="drawer" role="dialog" aria-modal="true" aria-label={t('تنظیمات', 'Settings')}>
        <header className="drawer-head">
          <div className="drawer-title">
            <Icon name="settings" size={19} />
            <h2>{t('تنظیمات', 'Settings')}</h2>
          </div>
          <button type="button" className="icon-btn" onClick={closeSettings} aria-label={t('بستن', 'Close')}>
            <Icon name="close" size={18} />
          </button>
        </header>

        <div className="drawer-body">
          <section className="set-section">
            <h3>{t('نمایش', 'Appearance')}</h3>
            <div className="set-row">
              <span className="set-label">{t('پوسته', 'Theme')}</span>
              <Segmented
                value={prefs.theme}
                onChange={(v) => setPref('theme', v)}
                options={[
                  { value: 'light', label: t('روشن', 'Light'), icon: 'sun' },
                  { value: 'dark', label: t('تیره', 'Dark'), icon: 'moon' },
                  { value: 'system', label: t('سیستم', 'System'), icon: 'monitor' },
                ]}
              />
            </div>
            <div className="set-row">
              <span className="set-label">{t('زبان و جهت', 'Language & direction')}</span>
              <Segmented
                value={prefs.language}
                onChange={(v) => setPref('language', v)}
                options={[
                  { value: 'fa', label: 'فارسی · RTL' },
                  { value: 'en', label: 'English · LTR' },
                ]}
              />
            </div>
            <div className="set-row">
              <span className="set-label">{t('اندازهٔ قلم', 'Font size')}</span>
              <Segmented
                value={prefs.fontSize}
                onChange={(v) => setPref('fontSize', v)}
                options={[
                  { value: 'sm', label: t('کوچک', 'Small'), icon: 'type' },
                  { value: 'md', label: t('متوسط', 'Medium') },
                  { value: 'lg', label: t('بزرگ', 'Large') },
                ]}
              />
            </div>
            <div className="set-row">
              <span className="set-label">{t('فاصلهٔ صفحه', 'Density')}</span>
              <Segmented
                value={prefs.density}
                onChange={(v) => setPref('density', v)}
                options={[
                  { value: 'comfortable', label: t('راحت', 'Comfortable') },
                  { value: 'compact', label: t('فشرده', 'Compact') },
                ]}
              />
            </div>
            <div className="set-row">
              <span className="set-label">{t('رنگ تأکیدی', 'Accent color')}</span>
              <div className="swatches" role="group">
                {accents.map((a) => (
                  <button
                    key={a.value}
                    type="button"
                    className={`swatch${prefs.accent === a.value ? ' active' : ''}`}
                    style={{ background: a.color }}
                    title={fa ? a.labelFa : a.labelEn}
                    aria-label={fa ? a.labelFa : a.labelEn}
                    aria-pressed={prefs.accent === a.value}
                    onClick={() => setPref('accent', a.value)}
                  />
                ))}
              </div>
            </div>
            <div className="set-row inline">
              <span className="set-label">{t('انیمیشن‌ها', 'Animations')}</span>
              <button
                type="button"
                role="switch"
                aria-checked={prefs.animations}
                className={`switch${prefs.animations ? ' on' : ''}`}
                onClick={() => setPref('animations', !prefs.animations)}
              >
                <span />
              </button>
            </div>
          </section>

          <section className="set-section">
            <h3>{t('جستجو و هوش مصنوعی', 'Search & AI')}</h3>
            <div className="set-row inline">
              <span className="set-label">
                {t('جست‌وجوی ایمن', 'Safe Search')}
                {safeSearchForced && (
                  <small className="set-lock">{t('قفل‌شده توسط مدیر', 'Locked by administrator')}</small>
                )}
              </span>
              <button
                type="button"
                role="switch"
                aria-checked={safeSearchForced ? true : prefs.safeSearch}
                aria-disabled={safeSearchForced}
                disabled={safeSearchForced}
                className={`switch${safeSearchForced || prefs.safeSearch ? ' on' : ''}`}
                onClick={() => {
                  if (!safeSearchForced) setPref('safeSearch', !prefs.safeSearch);
                }}
              >
                <span />
              </button>
            </div>
            <p className="set-hint">
              {safeSearchForced
                ? t(
                    'جست‌وجوی ایمن توسط مدیر برای همهٔ کاربران روشن و قفل شده است؛ محتوای نامناسب، خشونت‌آمیز و غیراخلاقی حذف یا برچسب‌گذاری می‌شود.',
                    'Safe Search is turned on and locked by the administrator for every user; adult, violent and immoral content is filtered and tagged unsafe.',
                  )
                : t(
                    'با روشن بودن جست‌وجوی ایمن، محتوای مستهجن، خشونت‌آمیز و غیراخلاقی از نتیجه‌ها حذف می‌شود و نتیجه‌های نامناسب برای برچسب‌گذاری به موتور جستجو و عامل هوش مصنوعی سپرده می‌شوند. پیش‌فرض روشن است.',
                    'When Safe Search is on, adult, violent and immoral content is removed from results and flagged candidates are tagged unsafe by the search engine and AI sorter. On by default.',
                  )}
            </p>
            <div className="set-row inline">
              <span className="set-label">{t('نمایش خلاصهٔ هوش مصنوعی', 'AI Overview on results')}</span>
              <button
                type="button"
                role="switch"
                aria-checked={prefs.aiOverview}
                className={`switch${prefs.aiOverview ? ' on' : ''}`}
                onClick={() => setPref('aiOverview', !prefs.aiOverview)}
              >
                <span />
              </button>
            </div>
            <div className="set-row inline">
              <span className="set-label">{t('نمایش تاریخ نتیجه‌ها', 'Show result dates')}</span>
              <button
                type="button"
                role="switch"
                aria-checked={prefs.resultDates}
                className={`switch${prefs.resultDates ? ' on' : ''}`}
                onClick={() => setPref('resultDates', !prefs.resultDates)}
              >
                <span />
              </button>
            </div>
            {aiSortAvailable && (
              <>
                <div className="set-row inline">
                  <span className="set-label">{t('مرتب‌سازی نتایج با هوش مصنوعی', 'AI sorting (top 50 results)')}</span>
                  <button
                    type="button"
                    role="switch"
                    aria-checked={prefs.aiSort}
                    className={`switch${prefs.aiSort ? ' on' : ''}`}
                    onClick={() => setPref('aiSort', !prefs.aiSort)}
                  >
                    <span />
                  </button>
                </div>
                <p className="set-hint">
                  {t(
                    'پس از الگوریتم جستجو، ۵۰ نتیجهٔ اول به‌صورت JSON به مدل هوش مصنوعی داده می‌شود و مدل آن‌ها را بر اساس ارتباط با پرسش شما مرتب می‌کند. پیش‌فرض خاموش است.',
                    'After the search algorithm, the top 50 results are sent to the AI model as JSON and reordered by relevance to your query. Off by default.',
                  )}
                </p>
              </>
            )}
            <div className="set-row inline">
              <span className="set-label">{t('برچسب‌های پاسخ AI', 'AI answer actions')}</span>
              <button
                type="button"
                role="switch"
                aria-checked={prefs.aiStyles}
                className={`switch${prefs.aiStyles ? ' on' : ''}`}
                onClick={() => setPref('aiStyles', !prefs.aiStyles)}
              >
                <span />
              </button>
            </div>
            <div className="set-row">
              <span className="set-label">{t('سبک پاسخ AI', 'AI answer style')}</span>
              <Segmented
                value={prefs.aiStyle}
                onChange={(v) => setPref('aiStyle', v)}
                options={[
                  { value: 'concise', label: t('کوتاه', 'Concise') },
                  { value: 'balanced', label: t('متعادل', 'Balanced') },
                  { value: 'detailed', label: t('کامل', 'Detailed') },
                ]}
              />
            </div>
          </section>

          <section className="set-section">
            <h3>{t('فیلترهای پیشرفتهٔ جستجو', 'Advanced search filters')}</h3>
            <p className="set-hint">
              {t(
                'این فیلترها فقط هنگام جستجو به‌صورت عملگر به پرس‌وجو اضافه می‌شوند.',
                'These are appended as search operators only when you apply them.',
              )}
            </p>
            <div className="filter-grid">
              <label>
                <span>{t('دامنه (site)', 'Site')}</span>
                <input dir="ltr" value={site} onChange={(e) => setSite(e.target.value)} placeholder="digiato.com" />
              </label>
              <label>
                <span>{t('زبان', 'Language')}</span>
                <select value={flang} onChange={(e) => setFlang(e.target.value)}>
                  <option value="">{t('همه', 'Any')}</option>
                  <option value="fa">فارسی</option>
                  <option value="en">English</option>
                </select>
              </label>
              <label>
                <span>{t('موضوع', 'Topic')}</span>
                <input value={topic} onChange={(e) => setTopic(e.target.value)} placeholder={t('فناوری', 'Technology')} />
              </label>
              <label>
                <span>{t('از تاریخ', 'After')}</span>
                <input dir="ltr" type="date" value={after} onChange={(e) => setAfter(e.target.value)} />
              </label>
              <label>
                <span>{t('تا تاریخ', 'Before')}</span>
                <input dir="ltr" type="date" value={before} onChange={(e) => setBefore(e.target.value)} />
              </label>
            </div>
            <div className="drawer-actions">
              <button type="button" className="btn primary" onClick={applyFilters}>
                {t('اعمال روی جستجو', 'Apply to search')}
              </button>
              <button type="button" className="btn ghost" onClick={resetPrefs}>
                {t('بازنشانی تنظیمات', 'Reset preferences')}
              </button>
            </div>
          </section>
        </div>
      </aside>
    </div>
  );
}
