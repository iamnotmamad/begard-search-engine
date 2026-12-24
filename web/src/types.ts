export interface Sitelink {
  title: string;
  url: string;
}

export interface SearchHit {
  title: string;
  url: string;
  domain: string;
  lang: string;
  published_at: string;
  snippet_html: string;
  score: number;
  topic?: string;
  rank: number;
  sitelinks?: Sitelink[];
}

export interface FacetCount {
  value: string;
  count: number;
}

export interface WebRescueOut {
  used: boolean;
  query: string;
  external_results: number;
  attempted: number;
  indexed: number;
  queued: number;
  sources?: string[];
  error?: string;
  skipped?: string;
  took_ms: number;
}

export interface LiveFeedbackOut {
  ok: boolean;
  vote: 'like' | 'dislike' | string;
  logged: boolean;
  csv: string;
  refresh: boolean;
  external_query?: string;
  external_results: number;
  crawler_added: number;
  attempted: number;
  indexed: number;
  improved: boolean;
  agent_used_llm: boolean;
  agent_page_relevant?: boolean;
  agent_error?: string;
  sources?: string[];
  error?: string;
  took_ms: number;
}

export interface SearchOut {
  query: string;
  count: number;
  page: number;
  total_pages: number;
  took_ms: number;
  sort: string;
  section?: string;
  intent: string;
  intent_label: string;
  lang: string;
  topic?: string;
  transliteration?: string;
  has_operator: boolean;
  is_question: boolean;
  facets: {
    topics: FacetCount[];
    languages: FacetCount[];
    domains: FacetCount[];
    years: FacetCount[];
  };
  suggestions?: string[];
  did_you_mean?: string;
  related_searches?: string[];
  ai_sorted?: boolean;
  safe_search?: boolean;
  ai_sort_used_llm?: boolean;
  ai_sort_took_ms?: number;
  ai_sort_error?: string;
  web_rescue?: WebRescueOut;
  results?: SearchHit[];
}

export interface AiSource {
  index: number;
  title: string;
  url: string;
  domain: string;
  snippet: string;
  topic: string;
  published_at: string;
  lang: string;
}

export interface AiDone {
  type: 'done';
  thread_id?: number | null;
  message_id?: number | null;
  model: string;
  used_llm: boolean;
  took_ms: number;
  followups: string[];
}

export type AiEvent =
  | { type: 'status'; step: string; text: string }
  | { type: 'sources'; sources: AiSource[] }
  | { type: 'delta'; text: string }
  | ({ type: 'done' } & Omit<AiDone, 'type'>)
  | { type: 'error'; message: string };

export interface User {
  id: number;
  username: string;
  display_name: string;
  email: string;
  created_at: number;
}

export interface UserStats {
  threads: number;
  messages: number;
  notebooks: number;
  searches: number;
}

export interface MeOut {
  authenticated: boolean;
  user: User | null;
  key: string;
  stats: UserStats;
  recent_searches: string[];
}

export interface Thread {
  id: number;
  user_key: string;
  title: string;
  mode: string;
  created_at: number;
  updated_at: number;
  message_count: number;
}

export interface ChatMessage {
  id: number;
  role: 'user' | 'assistant';
  content: string;
  sources: AiSource[];
  created_at: number;
}

export interface NotebookNote {
  id: number;
  notebook_id: number;
  content: string;
  created_at: number;
}

export interface Notebook {
  id: number;
  user_key?: string;
  title: string;
  created_at: number;
  notes: NotebookNote[];
}

export interface HomeStats {
  docs: number;
  domains: number;
  vocabulary: number;
  learned_edges: number;
  queue_pending: number;
  queue_crawled: number;
  queue_failed: number;
  total_body_chars: number;
}

export interface HomePost {
  title: string;
  url: string;
  domain: string;
  snippet: string;
  topic: string;
  published_at: string;
  lang: string;
}

export interface HomeDomain {
  domain: string;
  docs: number;
  topic: string;
}

export interface HomeOut {
  stats: HomeStats;
  recent_posts: HomePost[];
  top_domains: HomeDomain[];
  languages: FacetCount[];
}
