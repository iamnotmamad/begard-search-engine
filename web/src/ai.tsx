import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { jsonGet } from './api';

interface AiStatusCtx {
  /** True when the effective search-agent flag is on (startup or admin). */
  enabled: boolean;
  /** True when AI result sorting is effectively on. */
  aiSortEnabled: boolean;
  /** True when the admin locked Safe Search on for every user. */
  safeSearchForced: boolean;
  webFetchEnabled: boolean;
  rescueEnabled: boolean;
  sorterAgentEnabled: boolean;
  finderHelperEnabled: boolean;
  resultAgentEnabled: boolean;
}

const Ctx = createContext<AiStatusCtx>({
  enabled: false,
  aiSortEnabled: false,
  safeSearchForced: false,
  webFetchEnabled: false,
  rescueEnabled: false,
  sorterAgentEnabled: false,
  finderHelperEnabled: false,
  resultAgentEnabled: false,
});

interface AiStatusResp {
  available?: boolean;
  safe_search_forced?: boolean;
  config?: { enabled?: boolean; ai_sort?: boolean; web_fetch?: boolean; rescue?: boolean };
  effective?: {
    search_agent?: boolean;
    ai_sort?: boolean;
    web_fetch?: boolean;
    rescue?: boolean;
    sorter_agent?: boolean;
    finder_helper_agent?: boolean;
    result_agent?: boolean;
    safe_search_forced?: boolean;
  };
}

export function AiStatusProvider({ children }: { children: ReactNode }) {
  const [cfg, setCfg] = useState<AiStatusCtx>({
    enabled: false,
    aiSortEnabled: false,
    safeSearchForced: false,
    webFetchEnabled: false,
    rescueEnabled: false,
    sorterAgentEnabled: false,
    finderHelperEnabled: false,
    resultAgentEnabled: false,
  });

  useEffect(() => {
    let alive = true;
    const load = () => {
      jsonGet<AiStatusResp>('/api/v1/ai/status')
        .then((d) => {
          if (!alive) return;
          const e = d.effective || {};
          setCfg({
            enabled: Boolean(d.available ?? e.search_agent ?? d.config?.enabled),
            aiSortEnabled: Boolean(e.ai_sort ?? d.config?.ai_sort),
            safeSearchForced: Boolean(d.safe_search_forced ?? e.safe_search_forced),
            webFetchEnabled: Boolean(e.web_fetch ?? d.config?.web_fetch),
            rescueEnabled: Boolean(e.rescue ?? d.config?.rescue),
            sorterAgentEnabled: Boolean(e.sorter_agent),
            finderHelperEnabled: Boolean(e.finder_helper_agent),
            resultAgentEnabled: Boolean(e.result_agent),
          });
        })
        .catch(() => {
          if (alive) {
            setCfg((c) => ({ ...c, enabled: false, aiSortEnabled: false }));
          }
        });
    };
    load();
    // Pick up live admin flag changes (optional features / Safe Search lock).
    const id = window.setInterval(load, 20000);
    window.addEventListener('focus', load);
    return () => {
      alive = false;
      window.clearInterval(id);
      window.removeEventListener('focus', load);
    };
  }, []);

  return <Ctx.Provider value={cfg}>{children}</Ctx.Provider>;
}

export function useAiStatus(): AiStatusCtx {
  return useContext(Ctx);
}

export function useAiEnabled(): boolean {
  return useContext(Ctx).enabled;
}

export function useAiSortAvailable(): boolean {
  const ctx = useContext(Ctx);
  return ctx.enabled && ctx.aiSortEnabled;
}

export function useSafeSearchForced(): boolean {
  return useContext(Ctx).safeSearchForced;
}
