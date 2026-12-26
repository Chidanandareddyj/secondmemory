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
  taskId?: string | null;
  /** Accept the Rust field name during rollout; new payloads should use taskId. */
  task_id?: string | null;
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

export type CustomModelConfig = {
  url: string;
  model: string;
  hasKey: boolean;
};

export type TaskStatus = "open" | "done" | "not_mine" | "cancelled" | string;
export type TaskAction = "done" | "snooze" | "not_mine" | "reopen" | "reschedule";
export type MemoryTask = {
  id: string;
  text: string;
  status: TaskStatus;
  dueAt: string | null;
  snoozedUntil: string | null;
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

export type Widget = {
  // Retired local recall remains in the wire type so older state can be read,
  // but it is never turned into a popup or panel recommendation.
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
  /** Backend service connectivity; browser connectivity is also checked in App. */
  offline?: boolean;
  /** A privacy-safe processing note supplied by the capture pipeline. */
  pipeline_note?: string;
  /** A privacy-safe description of the active collection and filtering state. */
  privacy_note?: string;
};

export type SuggestionCard = {
  kind: "cloud";
  id: string;
  title: string;
  subtitle: string;
  whyNow?: string;
  sourceLine?: string;
  copyText: string;
  openUrl?: string | null;
  copyValue?: string | null;
  sourceId?: string | null;
  sourceLabel?: string | null;
  memoryId: string;
  judged?: boolean;
  taskId?: string | null;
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

export const copyContext = (memory: LocalMemory) => {
  const [latest, ...history] = memory.sources;
  const purpose =
    memory.kind === "Project" && latest && !latest.overview
      ? history.find((s) => s.overview)
      : undefined;
  return [purpose?.detail, latest?.detail].filter(Boolean).join("\n");
};

export const cardFromWidget = (w: Widget): SuggestionCard | null => {
  if (!w.suggestion) return null;
  const s = w.suggestion;
  const title = firstSentence(s.text);
  const taskId = s.taskId ?? s.task_id;
  return {
    kind: "cloud",
    id: taskId ? `task:${taskId}` : `cloud:${s.memory_id}`,
    title,
    subtitle: (taskId || s.text.length > title.length ? s.text : s.why_now).replace(/\s+/g, " ").trim(),
    whyNow: s.why_now,
    sourceLine: [
      taskId ? "Task reminder" : s.judged ? "AI reviewed" : "Search match",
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
    taskId,
  };
};

export const kindLabel = (kind: string, observations: number) =>
  `A ${kind.toLowerCase()} · seen ${observations} ${observations === 1 ? "time" : "times"}`;
