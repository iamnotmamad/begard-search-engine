import { jsonGet } from './api';

const KEY = 'begard_search_history_v1';
const MAX = 20;

export function loadLocalHistory(): string[] {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) || '[]');
    if (!Array.isArray(raw)) return [];
    return raw.filter((x): x is string => typeof x === 'string' && x.trim().length > 0).slice(0, MAX);
  } catch {
    return [];
  }
}

export function saveLocalHistory(items: string[]) {
  try {
    localStorage.setItem(KEY, JSON.stringify(items.slice(0, MAX)));
  } catch {
    /* ignore storage errors */
  }
  window.dispatchEvent(new Event('begard:history'));
}

export function mergeHistory(primary: string[], secondary: string[]): string[] {
  const out: string[] = [];
  for (const item of [...primary, ...secondary]) {
    const q = item.trim();
    if (q && !out.includes(q)) out.push(q);
    if (out.length >= MAX) break;
  }
  return out;
}

export function addHistory(query: string) {
  const q = query.trim();
  if (!q) return;
  const next = mergeHistory([q], loadLocalHistory());
  saveLocalHistory(next);
}

export function removeLocalHistory(query: string) {
  saveLocalHistory(loadLocalHistory().filter((x) => x !== query));
}

export function clearLocalHistory() {
  saveLocalHistory([]);
}

export async function fetchServerHistory(): Promise<string[]> {
  try {
    const d = await jsonGet<{ items?: string[] }>('/api/v1/history');
    return Array.isArray(d.items) ? d.items : [];
  } catch {
    return [];
  }
}

export async function deleteServerHistory(query?: string) {
  try {
    const url = query ? `/api/v1/history?q=${encodeURIComponent(query)}` : '/api/v1/history';
    await fetch(url, { method: 'DELETE', credentials: 'same-origin' });
  } catch {
    /* ignore network errors; local history is already updated */
  }
}
