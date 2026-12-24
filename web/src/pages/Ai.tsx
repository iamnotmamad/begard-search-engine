import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { encodeQuery, jsonDelete, jsonGet, jsonPost } from '../api';
import { AccountMenu, Favicon, Markdown, SourceChips, Spinner, TopBar } from '../components';
import { Icon, LogoMark } from '../icons';
import { addHistory } from '../history';
import { useAiEnabled, useSafeSearchForced } from '../ai';
import { stripMarkdown } from '../markdown';
import { navigate, useLocation } from '../router';
import { pick, useSettings } from '../settings';
import type { AiEvent, AiSource, ChatMessage, Thread } from '../types';
import { useAuth } from '../auth';

interface UiMessage {
  id: string;
  dbId?: number;
  role: 'user' | 'assistant';
  content: string;
  sources: AiSource[];
  followups?: string[];
  streaming?: boolean;
  status?: string;
  feedback?: 0 | 1 | -1;
  error?: string | null;
}

function ThreadRow({
  thread,
  active,
  onOpen,
  onRename,
  onDelete,
}: {
  thread: Thread;
  active: boolean;
  onOpen: () => void;
  onRename: () => void;
  onDelete: () => void;
}) {
  const { lang } = useSettings();
  const [menu, setMenu] = useState(false);
  return (
    <div className={`thread-row${active ? ' active' : ''}`}>
      <button type="button" className="thread-main" onClick={onOpen} title={thread.title || pick(lang, 'گفتگوی بدون عنوان', 'Untitled chat')}>
        <Icon name="message" size={15} />
        <span>{thread.title || pick(lang, 'گفتگوی بدون عنوان', 'Untitled chat')}</span>
      </button>
      <button type="button" className="thread-more" onClick={() => setMenu((v) => !v)} aria-label={pick(lang, 'گزینه‌ها', 'More')}>
        <Icon name="sliders" size={14} />
      </button>
      {menu && (
        <div className="thread-menu" onMouseLeave={() => setMenu(false)}>
          <button type="button" onClick={() => { setMenu(false); onRename(); }}>
            <Icon name="edit" size={14} /> {pick(lang, 'تغییر نام', 'Rename')}
          </button>
          <button type="button" className="danger" onClick={() => { setMenu(false); onDelete(); }}>
            <Icon name="trash" size={14} /> {pick(lang, 'حذف', 'Delete')}
          </button>
        </div>
      )}
    </div>
  );
}

export function AiPage() {
  const { lang } = useSettings();
  const aiEnabled = useAiEnabled();
  if (aiEnabled) return <AiChatPage />;
  const t = (f: string, e: string) => pick(lang, f, e);
  return (
    <div className="app-page">
      <TopBar />
      <main className="page-main narrow">
        <section className="panel">
          <h1>{t('حالت هوش مصنوعی غیرفعال است', 'AI Mode is off')}</h1>
          <p className="lead">
            {t(
              'برای فعال‌کردن پاسخ‌های هوش مصنوعی و حالت گفتگو، سرور را با پرچم --search-agent اجرا کنید.',
              'To enable AI Overview and AI Mode chat, start the server with the --search-agent flag.',
            )}
          </p>
          <button type="button" className="btn primary" onClick={() => navigate('/')}>
            {t('بازگشت به جستجو', 'Back to search')}
          </button>
        </section>
      </main>
    </div>
  );
}

function AiChatPage() {
  const { lang, prefs } = useSettings();
  const safeForced = useSafeSearchForced();
  const safeSearchOn = safeForced || prefs.safeSearch;
  const { me } = useAuth();
  const loc = useLocation();
  const params = useMemo(() => new URLSearchParams(loc.search), [loc.search]);
  const initialQ = (params.get('q') || '').trim();
  const initialThread = parseInt(params.get('thread') || '', 10) || null;

  const [threads, setThreads] = useState<Thread[]>([]);
  const [threadId, setThreadId] = useState<number | null>(initialThread);
  const [messages, setMessages] = useState<UiMessage[]>([]);
  const [input, setInput] = useState('');
  const [sending, setSending] = useState(false);
  const [sidebarOpen, setSidebarOpen] = useState(false);
  const [filter, setFilter] = useState('');
  const [loadingThread, setLoadingThread] = useState(false);
  const [lastQuery, setLastQuery] = useState(initialQ);
  const esRef = useRef<EventSource | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const taRef = useRef<HTMLTextAreaElement>(null);
  const bootRef = useRef(false);
  const lastSentRef = useRef('');

  const t = (f: string, e: string) => pick(lang, f, e);

  const loadThreads = useCallback(async () => {
    try {
      const d = await jsonGet<{ threads: Thread[] }>('/api/v1/ai/threads');
      setThreads(d.threads || []);
    } catch { /* ignore */ }
  }, []);

  useEffect(() => {
    void loadThreads();
    return () => esRef.current?.close();
  }, [loadThreads]);

  useEffect(() => {
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [messages]);

  const autoGrow = () => {
    const ta = taRef.current;
    if (!ta) return;
    ta.style.height = 'auto';
    ta.style.height = Math.min(220, ta.scrollHeight) + 'px';
  };

  const openThread = useCallback(async (id: number): Promise<number | null> => {
    esRef.current?.close();
    setSending(false);
    setSidebarOpen(false);
    setLoadingThread(true);
    try {
      const d = await jsonGet<{ thread: Thread; messages: ChatMessage[] }>(`/api/v1/ai/threads/${id}`);
      setThreadId(d.thread.id);
      setMessages(
        (d.messages || []).map((m) => ({
          id: `db-${m.id}`,
          dbId: m.id,
          role: m.role,
          content: m.content,
          sources: m.sources || [],
        })),
      );
      window.history.replaceState({}, '', `/ai?${encodeQuery({ thread: id })}`);
      return d.thread.id;
    } catch {
      setThreadId(null);
      setMessages([]);
      return null;
    } finally {
      setLoadingThread(false);
    }
  }, []);

  const newThread = () => {
    esRef.current?.close();
    setSending(false);
    setThreadId(null);
    setMessages([]);
    setSidebarOpen(false);
    window.history.replaceState({}, '', '/ai');
    window.setTimeout(() => taRef.current?.focus(), 40);
  };

  const send = useCallback(
    (raw: string, threadOverride?: number | null) => {
      const q = raw.trim();
      if (!q || sending) return;
      const activeThread = threadOverride ?? threadId;
      addHistory(q);
      lastSentRef.current = q;
      setLastQuery(q);
      esRef.current?.close();
      const userMsg: UiMessage = { id: `u-${Date.now()}`, role: 'user', content: q, sources: [] };
      const asstId = `a-${Date.now()}`;
      const asstMsg: UiMessage = { id: asstId, role: 'assistant', content: '', sources: [], streaming: true, status: t('در حال جستجو در منابع…', 'Searching sources…') };
      setMessages((m) => [...m, userMsg, asstMsg]);
      setInput('');
      setSending(true);
      window.setTimeout(autoGrow, 0);
      window.history.replaceState({}, '', `/ai?${encodeQuery({ q, thread: activeThread || undefined })}`);

      let text = '';
      let sources: AiSource[] = [];
      let raf = 0;
      let pending = '';
      const flush = () => {
        raf = 0;
        if (pending) {
          text += pending;
          pending = '';
        }
        const snapshot = text;
        setMessages((list) => list.map((m) => (m.id === asstId ? { ...m, content: snapshot } : m)));
      };

      const es = new EventSource(
        `/api/v1/ai/stream?${encodeQuery({
          mode: 'chat',
          q,
          thread: activeThread || undefined,
          style: prefs.aiStyle,
          safe_search: safeSearchOn ? 1 : 0,
        })}`,
      );
      esRef.current = es;
      es.onmessage = (ev) => {
        let d: AiEvent;
        try { d = JSON.parse(ev.data); } catch { return; }
        if (d.type === 'status') {
          setMessages((list) => list.map((m) => (m.id === asstId ? { ...m, status: d.text } : m)));
        } else if (d.type === 'sources') {
          sources = d.sources || [];
          setMessages((list) => list.map((m) => (m.id === asstId ? { ...m, sources } : m)));
        } else if (d.type === 'delta') {
          pending += d.text;
          if (!raf) raf = window.requestAnimationFrame(flush);
        } else if (d.type === 'done') {
          if (pending) { text += pending; pending = ''; }
          if (raf) window.cancelAnimationFrame(raf);
          es.close();
          esRef.current = null;
          if (d.thread_id) setThreadId(d.thread_id);
          setMessages((list) =>
            list.map((m) =>
              m.id === asstId
                ? { ...m, content: text, sources, streaming: false, status: '', followups: d.followups || [], dbId: d.message_id || undefined }
                : m,
            ),
          );
          setSending(false);
          void loadThreads();
          if (d.thread_id) window.history.replaceState({}, '', `/ai?${encodeQuery({ thread: d.thread_id })}`);
        } else if (d.type === 'error') {
          es.close();
          esRef.current = null;
          setMessages((list) => list.map((m) => (m.id === asstId ? { ...m, streaming: false, status: '', error: d.message } : m)));
          setSending(false);
        }
      };
      es.onerror = () => {
        es.close();
        esRef.current = null;
        setSending(false);
        setMessages((list) =>
          list.map((m) =>
            m.id === asstId && m.streaming
              ? { ...m, streaming: false, status: '', error: t('ارتباط با عامل هوش مصنوعی قطع شد.', 'Connection to the AI agent was lost.') }
              : m,
          ),
        );
      };
    },
    [sending, threadId, prefs.aiStyle, loadThreads, lang, safeSearchOn],
  );

  // Boot from ?q= or ?thread= once.
  useEffect(() => {
    if (bootRef.current) return;
    bootRef.current = true;
    if (initialThread) {
      void openThread(initialThread).then((opened) => {
        // Seeded thread from the results-page AI Overview: continue from the
        // existing answer by sending the follow-up inside that same thread.
        if (initialQ) {
          if (opened) send(initialQ, opened);
          else send(initialQ);
        }
      });
    } else if (initialQ) {
      send(initialQ);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // If the user navigates to /ai?q=... from another page while mounted.
  useEffect(() => {
    if (!bootRef.current) return;
    if (initialQ && initialQ !== lastSentRef.current && !sending && !initialThread) {
      send(initialQ);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initialQ]);

  const filteredThreads = threads.filter((th) =>
    !filter.trim() || (th.title || '').toLowerCase().includes(filter.trim().toLowerCase()),
  );

  const renameThread = async (th: Thread) => {
    const next = window.prompt(t('نام جدید گفتگو:', 'New chat title:'), th.title);
    if (!next || !next.trim()) return;
    await jsonPost(`/api/v1/ai/threads/${th.id}`, { title: next.trim() });
    void loadThreads();
  };

  const deleteThread = async (th: Thread) => {
    if (!window.confirm(t('این گفتگو حذف شود؟', 'Delete this chat?'))) return;
    await jsonDelete(`/api/v1/ai/threads/${th.id}`);
    if (threadId === th.id) newThread();
    void loadThreads();
  };

  const feedback = async (m: UiMessage, value: 1 | -1) => {
    if (!m.dbId) return;
    try {
      await jsonPost('/api/v1/ai/feedback', { message_id: m.dbId, value });
      setMessages((list) => list.map((x) => (x.id === m.id ? { ...x, feedback: x.feedback === value ? 0 : value } : x)));
    } catch { /* ignore */ }
  };

  const suggestions = [
    { fa: 'هوش مصنوعی چیست و چه کاربردهایی دارد؟', en: 'What is artificial intelligence and what is it used for?' },
    { fa: 'بهترین گوشی‌های بازار ایران را مقایسه کن', en: 'Compare the best phones on the market' },
    { fa: 'چطور پایتون یاد بگیرم؟ یک مسیر یادگیری بده', en: 'How do I learn Python? Give me a learning path' },
    { fa: 'آخرین اخبار فناوری را خلاصه کن', en: 'Summarize the latest technology news' },
  ];

  return (
    <div className={`ai-shell${sidebarOpen ? ' side-open' : ''}`}>
      <aside className="ai-side" aria-label={t('نوار کناری AI Mode', 'AI Mode sidebar')}>
        <div className="ai-side-head">
          <a className="logo small" href="/" onClick={(e) => { e.preventDefault(); navigate('/'); }}>
            <LogoMark size={22} />
            <span>بگرد</span>
          </a>
          <button type="button" className="icon-btn mobile-only" onClick={() => setSidebarOpen(false)} aria-label={t('بستن', 'Close')}>
            <Icon name="close" size={18} />
          </button>
        </div>
        <button type="button" className="btn primary new-chat" onClick={newThread}>
          <Icon name="plus" size={16} /> {t('گفتگوی جدید', 'New chat')}
        </button>
        <div className="side-search">
          <Icon name="search" size={15} />
          <input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder={t('جستجو در گفتگوها…', 'Search chats…')} />
        </div>
        <a className="side-link" href="/search" onClick={(e) => { e.preventDefault(); navigate('/search'); }}>
          <Icon name="search" size={16} /> {t('جستجوی وب', 'Web search')}
        </a>
        <a className="side-link" href="/" onClick={(e) => { e.preventDefault(); navigate('/'); }}>
          <Icon name="home" size={16} /> {t('صفحهٔ اصلی', 'Home')}
        </a>
        <div className="side-sec-head">
          <span>{t('گفتگوهای اخیر', 'Recent chats')}</span>
        </div>
        {!me?.user && (
          <a className="side-login-note" href="/login" onClick={(e) => { e.preventDefault(); navigate('/login'); }}>
            <Icon name="user" size={15} />
            <span>{t('برای ذخیرهٔ چت‌ها وارد شوید', 'Sign in to save your chats')}</span>
          </a>
        )}
        <div className="thread-list">
          {filteredThreads.length === 0 && (
            <p className="side-empty">{t('هنوز گفتگویی ندارید.', 'No chats yet.')}</p>
          )}
          {filteredThreads.map((th) => (
            <ThreadRow
              key={th.id}
              thread={th}
              active={threadId === th.id}
              onOpen={() => void openThread(th.id)}
              onRename={() => void renameThread(th)}
              onDelete={() => void deleteThread(th)}
            />
          ))}
        </div>
        <div className="ai-side-foot">
          {me?.user ? (
            <a className="side-user" href="/account" onClick={(e) => { e.preventDefault(); navigate('/account'); }}>
              <Icon name="user" size={16} />
              <span>{me.user.display_name}</span>
            </a>
          ) : (
            <a className="side-user" href="/login" onClick={(e) => { e.preventDefault(); navigate('/login'); }}>
              <Icon name="user" size={16} />
              <span>{t('ورود / ثبت‌نام', 'Sign in')}</span>
            </a>
          )}
          <AccountMenu />
        </div>
      </aside>
      {sidebarOpen && <div className="side-backdrop" onClick={() => setSidebarOpen(false)} />}

      <div className="ai-main">
        <header className="ai-top">
          <button type="button" className="icon-btn mobile-only" onClick={() => setSidebarOpen(true)} aria-label={t('منو', 'Menu')} title={t('گفتگوها', 'Chats')}>
            <Icon name="menu" size={19} />
          </button>
          <span className="ai-title"><Icon name="sparkles" size={16} /> AI Mode</span>
          <span className="spacer" />
          <button type="button" className="text-btn" onClick={() => navigate(lastQuery ? `/search?${encodeQuery({ q: lastQuery })}` : '/search')}>
            <Icon name="search" size={15} /> {t('جستجوی وب', 'Web search')}
          </button>
          <button type="button" className="icon-btn small" onClick={newThread} title={t('گفتگوی جدید', 'New chat')} aria-label={t('گفتگوی جدید', 'New chat')}>
            <Icon name="plus" size={17} />
          </button>
        </header>

        <div className="ai-scroll" ref={scrollRef}>
          <div className="ai-center">
            {messages.length === 0 && !loadingThread && (
              <div className="ai-welcome">
                <div className="ai-welcome-mark"><LogoMark size={46} /></div>
                <h1>{t('چه چیزی را بررسی کنیم؟', 'What should we look into?')}</h1>
                <p>{t('پاسخ‌ها بر پایهٔ منابع ایندکس‌شدهٔ بگرد ساخته می‌شوند و منبع هر نکته مشخص است.', 'Answers are grounded in Begard’s indexed sources, with citations for every point.')}</p>
                {!me?.user && (
                  <a className="welcome-login" href="/login" onClick={(e) => { e.preventDefault(); navigate('/login'); }}>
                    <Icon name="user" size={15} />
                    {t('برای ذخیرهٔ چت‌ها وارد شوید', 'Sign in to save your chats')}
                  </a>
                )}
                <div className="ai-suggestions">
                  {suggestions.map((s) => (
                    <button
                      type="button"
                      key={s.en}
                      onClick={() => send(lang === 'fa' ? s.fa : s.en)}
                    >
                      {lang === 'fa' ? s.fa : s.en}
                    </button>
                  ))}
                </div>
              </div>
            )}
            {loadingThread && <Spinner label={t('در حال بارگذاری گفتگو…', 'Loading chat…')} />}
            {messages.map((m) =>
              m.role === 'user' ? (
                <div className="msg user" key={m.id}>
                  <div className="msg-bubble">{m.content}</div>
                </div>
              ) : (
                <div className="msg assistant" key={m.id}>
                  <div className="msg-avatar"><Icon name="sparkles" size={16} /></div>
                  <div className="msg-body">
                    {m.streaming && !m.content && (
                      <div className="ai-stage">
                        <span className="pulse-dot" />
                        <span>{m.status || t('در حال نوشتن پاسخ…', 'Writing answer…')}</span>
                      </div>
                    )}
                    {m.content && <Markdown md={m.content} />}
                    {m.streaming && m.content && <span className="typing-cursor" />}
                    {m.error && <p className="ai-error">{m.error}</p>}
                    {!m.streaming && m.sources.length > 0 && <SourceChips sources={m.sources} />}
                    {!m.streaming && m.content && (
                      <div className="msg-actions">
                        <button
                          type="button"
                          className="text-btn"
                          onClick={() => navigator.clipboard?.writeText(m.content).catch(() => {})}
                          title={t('کپی', 'Copy')}
                        >
                          <Icon name="copy" size={15} />
                        </button>
                        {prefs.aiStyles && m.dbId && (
                          <>
                            <button
                              type="button"
                              className={`text-btn${m.feedback === 1 ? ' active' : ''}`}
                              onClick={() => void feedback(m, 1)}
                              title={t('پاسخ خوب بود', 'Good answer')}
                            >
                              <Icon name="thumbUp" size={15} />
                            </button>
                            <button
                              type="button"
                              className={`text-btn${m.feedback === -1 ? ' active' : ''}`}
                              onClick={() => void feedback(m, -1)}
                              title={t('پاسخ خوب نبود', 'Bad answer')}
                            >
                              <Icon name="thumbDown" size={15} />
                            </button>
                          </>
                        )}
                        <button
                          type="button"
                          className="text-btn"
                          onClick={() => {
                            const url = `/search?${encodeQuery({ q: stripMarkdown(m.content, 90) })}`;
                            navigate(url);
                          }}
                        >
                          <Icon name="globe" size={15} /> {t('جستجوی وب', 'Web results')}
                        </button>
                      </div>
                    )}
                    {!m.streaming && m.followups && m.followups.length > 0 && (
                      <div className="followup-chips">
                        {m.followups.slice(0, 3).map((f) => (
                          <button type="button" key={f} onClick={() => send(f)}>{f}</button>
                        ))}
                      </div>
                    )}
                  </div>
                </div>
              ),
            )}
          </div>
        </div>

        <footer className="ai-footer">
          <div className="ai-center">
            <form
              className="composer"
              onSubmit={(e) => {
                e.preventDefault();
                send(input);
              }}
            >
              <textarea
                ref={taRef}
                rows={1}
                value={input}
                onChange={(e) => { setInput(e.target.value); autoGrow(); }}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && !e.shiftKey) {
                    e.preventDefault();
                    send(input);
                  }
                }}
                placeholder={t('از AI Mode بپرسید…', 'Ask AI Mode…')}
                aria-label={t('پرسش از AI Mode', 'Ask AI Mode')}
              />
              <div className="composer-bar">
                <span className="composer-mode"><Icon name="sparkles" size={13} /> AI Mode</span>
                <span className="spacer" />
                <button type="submit" className="composer-send" disabled={sending || !input.trim()} aria-label={t('ارسال', 'Send')}>
                  <Icon name="send" size={17} />
                </button>
              </div>
            </form>
            <p className="ai-hint">{t('پاسخ‌ها ممکن است ناقص باشند؛ منابع را بررسی کنید. Enter برای ارسال، Shift+Enter برای خط جدید.', 'Answers may be incomplete — check the sources. Enter to send, Shift+Enter for a new line.')}</p>
          </div>
        </footer>
      </div>
    </div>
  );
}
