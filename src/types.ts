export type Reminder = {
  id: string;
  text: string;
  when_iso: string;
  fired: boolean;
  undone: boolean;
};

export type Suggestion = {
  text: string;
  why_now: string;
  source_date?: string | null;
  source_id?: string | null;
  source_label?: string | null;
  memory_id: string;
  judged: boolean;
  open_url?: string | null;
  copy_value?: string | null;
};

export type Candidate = {
  content: string;
  kind: string;
  confidence: number;
  triggers: string[];
};

export type StoredSnapshot = {
  id: string;
  started_at: string;
  ended_at: string;
  app: string;
  window_title: string;
  url?: string | null;
  domain?: string | null;
  summary?: string | null;
  excerpt: string;
  chars: number;
  ingested: boolean;
};

export type ModelOption = { id: string; supports_images: boolean };
export type OpenRouterModel = {
  id: string;
  name: string;
  supports_images: boolean;
  context_length?: number | null;
};
export type AppConfig = {
  openrouter_models: ModelOption[];
  selected_openrouter_model?: string | null;
};

export type MemorySource = {
  episode_id: string;
  title: string;
  app: string;
  at: string;
  url?: string | null;
  detail: string;
  overview: boolean;
};

export type LocalMemory = {
  insight?: string | null;
  id: string;
  name: string;
  kind: string;
  observations: number;
  sources: MemorySource[];
};

export type GraphStatus = {
  connected: boolean;
  enabled: boolean;
  uploaded: number;
  pending: number;
  excluded: number;
  legacy: number;
  failed: number;
  status: string;
  search_status: string;
};

export type Intelligence = {
  enabled: boolean;
  model: string | null;
  has_key: boolean;
  used: number;
  limit: number;
  status: string;
  learning: Record<string, number>;
  graph: GraphStatus;
};

export type Widget = {
  recall?: { memory: LocalMemory; reason: string; ai?: boolean } | null;
  capturing: boolean;
  last_error: string;
  consented: boolean;
  provider: string;
  quota_note: string;
  sm_usage_ratio: number;
  suggestion: Suggestion | null;
  reminders: Reminder[];
  pending_contracts: Candidate[];
  denylist: string[];
  now_app: string;
  now_title: string;
  last_capture_at: string;
  capture_note: string;
  episodes_stored: number;
  retrieved_count: number;
};

export type CardKind = "local" | "cloud";

export type SuggestionCard = {
  kind: CardKind;
  id: string;
  title: string;
  subtitle: string;
  whyNow?: string;
  nextStep?: string;
  sourceLine?: string;
  earlier?: number;
  copyText: string;
  openUrl?: string | null;
  copyValue?: string | null;
  sourceId?: string | null;
  sourceLabel?: string | null;
  memoryId: string;
  judged?: boolean;
  ai?: boolean;
  memory?: LocalMemory;
};

export const formatWhen = (iso: string) => {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleString();
};

export const formatShort = (iso: string) => {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleDateString(undefined, { day: "numeric", month: "short" });
};

export const sourceHost = (value?: string | null) => {
  if (!value) return null;
  try {
    const url = new URL(value);
    if (["http:", "https:"].includes(url.protocol) && !url.username && !url.password) return url.host;
  } catch {
    return null;
  }
  return null;
};

export const modelLabel = (m: OpenRouterModel) =>
  `${m.id}${m.name && m.name !== m.id ? ` · ${m.name}` : ""}${m.supports_images ? " · image input" : ""}`;

export const oneLine = (text: string, max = 90) => {
  const line = text.replace(/\s+/g, " ").trim();
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
};

export const firstSentence = (text: string) => {
  const t = text.replace(/\s+/g, " ").trim();
  const cut = t.search(/[.!?]/);
  if (cut > 12 && cut < 80) return t.slice(0, cut + 1);
  return oneLine(t, 72);
};

const nextStepFrom = (text: string) => {
  const m = text.match(/(?:next step|next:)\s*[:.]?\s*(.+)/i);
  return m ? m[1].trim() : null;
};

export const copyContext = (memory: LocalMemory) => {
  const [latest, ...history] = memory.sources;
  const purpose =
    memory.kind === "Project" && latest && !latest.overview
      ? history.find((s) => s.overview)
      : undefined;
  return [purpose?.detail, latest?.detail].filter(Boolean).join("\n");
};

export const cardFromWidget = (w: Widget): SuggestionCard | null => {
  if (w.recall) {
    const memory = w.recall.memory;
    const [latest, ...history] = memory.sources;
    const purpose =
      memory.kind === "Project" && latest && !latest.overview
        ? history.find((s) => s.overview)
        : undefined;
    const next =
      (latest && nextStepFrom(latest.detail)) ||
      memory.sources.map((s) => nextStepFrom(s.detail)).find(Boolean) ||
      undefined;
    const earlier = Math.max(0, memory.sources.length - 1);
    const source = latest || memory.sources[0];
    return {
      kind: "local",
      id: `local:${memory.id}`,
      title: memory.name,
      subtitle: (purpose?.detail || latest?.detail || memory.insight || w.recall.reason)
        .replace(/\s+/g, " ")
        .trim(),
      whyNow: w.recall.reason,
      nextStep: next || undefined,
      sourceLine: source
        ? `${source.title || source.app} · ${formatShort(source.at)}`
        : undefined,
      earlier,
      copyText: copyContext(memory),
      memoryId: memory.id,
      ai: w.recall.ai,
      memory,
    };
  }
  if (w.suggestion) {
    const s = w.suggestion;
    return {
      kind: "cloud",
      id: `cloud:${s.memory_id}`,
      title: firstSentence(s.text),
      subtitle: (s.text.length > firstSentence(s.text).length ? s.text : s.why_now)
        .replace(/\s+/g, " ")
        .trim(),
      whyNow: s.why_now,
      sourceLine: [
        s.judged ? "AI reviewed" : "Search match",
        s.source_date ? formatShort(s.source_date) : null,
        s.source_label || sourceHost(s.open_url) || `Memory ${s.memory_id}`,
      ]
        .filter(Boolean)
        .join(" · "),
      copyText: s.copy_value || s.text,
      openUrl: s.open_url,
      copyValue: s.copy_value,
      sourceId: s.source_id,
      sourceLabel: s.source_label,
      memoryId: s.memory_id,
      judged: s.judged,
    };
  }
  return null;
};

export const kindLabel = (kind: string, observations: number) =>
  `A ${kind.toLowerCase()} · seen ${observations} ${observations === 1 ? "time" : "times"}`;
