export async function jsonGet<T>(url: string): Promise<T> {
  const r = await fetch(url, { credentials: 'same-origin' });
  if (!r.ok) {
    let msg = r.statusText;
    try {
      const d = await r.json();
      msg = d.error || msg;
    } catch {
      /* ignore */
    }
    throw new Error(msg || `HTTP ${r.status}`);
  }
  return r.json() as Promise<T>;
}

export async function jsonPost<T = any>(url: string, body?: unknown): Promise<T> {
  const r = await fetch(url, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body ?? {}),
  });
  let d: any = null;
  try {
    d = await r.json();
  } catch {
    /* ignore */
  }
  if (!r.ok || d?.ok === false) {
    throw new Error(d?.error || r.statusText || `HTTP ${r.status}`);
  }
  return d as T;
}

export async function jsonDelete<T = any>(url: string): Promise<T> {
  const r = await fetch(url, { method: 'DELETE', credentials: 'same-origin' });
  let d: any = null;
  try {
    d = await r.json();
  } catch {
    /* ignore */
  }
  if (!r.ok || d?.ok === false) {
    throw new Error(d?.error || r.statusText || `HTTP ${r.status}`);
  }
  return d as T;
}

export function encodeQuery(obj: Record<string, string | number | undefined | null>): string {
  const sp = new URLSearchParams();
  for (const [k, v] of Object.entries(obj)) {
    if (v !== undefined && v !== null && v !== '') sp.set(k, String(v));
  }
  return sp.toString();
}
