import { useEffect } from 'react';
import { AuthProvider } from './auth';
import { AiStatusProvider } from './ai';
import { SettingsPanel, SettingsProvider, useSettings } from './settings';
import { useLocation } from './router';
import { HomePage } from './pages/Home';
import { ResultsPage } from './pages/Results';
import { AiPage } from './pages/Ai';
import { AboutPage, AccountPage, LoginPage, SignupPage } from './pages/Auth';
import { SuggestSitePage } from './pages/Suggest';
import { AdminCrawlPage } from './pages/AdminCrawl';

function Routes() {
  const loc = useLocation();

  useEffect(() => {
    const p = loc.pathname;
    const page =
      p === '/search' ? 'search' :
      p === '/ai' ? 'ai' :
      p === '/account' ? 'account' :
      p === '/about' ? 'about' :
      p === '/login' ? 'login' :
      p === '/signup' ? 'signup' :
      p === '/suggest-site' ? 'suggest' :
      p.startsWith('/admin') ? 'admin' : 'home';
    document.documentElement.setAttribute('data-page', page);
  }, [loc.pathname]);

  if (loc.pathname === '/search') return <ResultsPage />;
  if (loc.pathname === '/ai') return <AiPage />;
  if (loc.pathname === '/login') return <LoginPage />;
  if (loc.pathname === '/signup') return <SignupPage />;
  if (loc.pathname === '/account') return <AccountPage />;
  if (loc.pathname === '/about') return <AboutPage />;
  if (loc.pathname === '/suggest-site') return <SuggestSitePage />;
  if (loc.pathname === '/admin/crawl' || loc.pathname === '/admin') return <AdminCrawlPage />;
  return <HomePage />;
}

export default function App() {
  return (
    <SettingsProvider>
      <AuthProvider>
        <AiStatusProvider>
          <Routes />
          <SettingsPanel />
        </AiStatusProvider>
      </AuthProvider>
    </SettingsProvider>
  );
}
