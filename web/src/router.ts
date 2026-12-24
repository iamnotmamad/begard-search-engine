import { useEffect, useState } from 'react';

export interface RouteLocation {
  pathname: string;
  search: string;
}

export function navigate(to: string, replace = false) {
  if (replace) window.history.replaceState({}, '', to);
  else window.history.pushState({}, '', to);
  window.dispatchEvent(new Event('begard:navigate'));
}

export function useLocation(): RouteLocation {
  const [loc, setLoc] = useState<RouteLocation>(() => ({
    pathname: window.location.pathname,
    search: window.location.search,
  }));
  useEffect(() => {
    const update = () => setLoc({ pathname: window.location.pathname, search: window.location.search });
    window.addEventListener('popstate', update);
    window.addEventListener('begard:navigate', update);
    return () => {
      window.removeEventListener('popstate', update);
      window.removeEventListener('begard:navigate', update);
    };
  }, []);
  return loc;
}
