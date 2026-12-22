import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type Reminder = {
  id: string;
  text: string;
  when_iso: string;
  fired: boolean;
  undone: boolean;
};

type Suggestion = {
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

type Candidate = {
  content: string;
  kind: string;
  confidence: number;
  triggers: string[];
};

type StoredSnapshot = {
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

const formatWhen = (iso: string) => {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleString();
};

type ModelOption = { id: string; supports_images: boolean };
type OpenRouterModel = {
  id: string;
  name: string;
  supports_images: boolean;
  context_length?: number | null;
};
type AppConfig = {
  openrouter_models: ModelOption[];
  selected_openrouter_model?: string | null;
};

const modelLabel = (m: OpenRouterModel) =>
  `${m.id}${m.name && m.name !== m.id ? ` · ${m.name}` : ""}${m.supports_images ? " · image input" : ""}`;

type MemorySource = {
  episode_id: string;
  title: string;
  app: string;
  at: string;
  url?: string | null;
  detail: string;
  overview: boolean;
};
type LocalMemory = {
  insight?: string | null;
  id: string;
  name: string;
  kind: string;
  observations: number;
  sources: MemorySource[];
};

function SourceLine({source}: {source: MemorySource}) {
  return <p className="source-line">
    {source.title || source.app} · {formatWhen(source.at)}
    <span>{source.url || source.app}</span>
  </p>;
}

function MemoryCard({memory, reason, ai, onFeedback, onRate}: {
  memory: LocalMemory;
  reason?: string;
  ai?: boolean;
  onRate?: (useful: boolean) => Promise<void>;
  onFeedback: (forget: boolean) => Promise<void>;
}) {
  const [rating, setRating] = useState(false);
  const rate = async (useful: boolean) => {
    setRating(true);
    try { await onRate?.(useful); }
    finally { setRating(false); }
  };
  const [copied, setCopied] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [latest, ...history] = memory.sources;
  const purpose = memory.kind === "Project" && !latest.overview
    ? history.find(s => s.overview) : undefined;
  const context = [purpose?.detail, latest.detail].filter(Boolean).join("\n");
  return (
    <article className={reason ? "memory featured" : "memory"} aria-label={memory.name}>
      <div className="recall-top">
        <span className="eyebrow">{memory.kind} · Seen {memory.observations} {memory.observations === 1 ? "time" : "times"}</span>
        {reason && <button className="quiet" onClick={() => onFeedback(false)} title="Hide this topic for 24 hours">Dismiss</button>}
      </div>
      <h3>{memory.name}</h3>
      {reason && <p className="reason">{ai && <strong>AI suggestion · </strong>}{reason}</p>}
      {memory.insight && <div className="insight"><span className="eyebrow">AI summary</span><p>{memory.insight}</p></div>}
      {purpose && <div><p>{purpose.detail}</p><SourceLine source={purpose}/></div>}
      <p>{latest.detail}</p>
      <SourceLine source={latest}/>
      {history.length > 0 && (
        <details className="sources">
          <summary>Earlier sources ({history.length})</summary>
          {history.map(source => <div key={source.episode_id}>
            <p>{source.detail}</p>
            <SourceLine source={source} />
          </div>)}
        </details>
      )}
      <div className="row">
        <button className="copy" onClick={async () => {
          await navigator.clipboard.writeText(context);
          setCopied(true);
        }}>{copied ? "Copied" : "Copy details"}</button>
        {onRate && <>
          <button disabled={rating} onClick={() => rate(true)}>Useful</button>
          <button disabled={rating} onClick={() => rate(false)}>Less like this</button>
        </>}
        {!reason && <button className="quiet" onClick={() => setConfirm(!confirm)}>{confirm ? "Cancel" : "Forget"}</button>}
      </div>
      {onRate && <p className="muted">Ratings adjust future suggestions in the {memory.kind} category.</p>}
      {confirm && <div className="warn">
        <p>Remove this local memory? Snapshots and cloud records stay unchanged. New captures may create it again.</p>
        <button onClick={() => onFeedback(true)}>Forget local memory</button>
      </div>}
    </article>
  );
}

type Intelligence = {
  enabled: boolean;
  model: string | null;
  has_key: boolean;
  used: number;
  limit: number;
  status: string;
  learning: Record<string, number>;
  graph: GraphStatus;
};

type GraphStatus = {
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

function GraphPanel({graph, widget, refresh}: {
  graph: GraphStatus;
  widget: Widget;
  refresh: () => Promise<void>;
}) {
  const [saving, setSaving] = useState(false);
  const [failure, setFailure] = useState("");
  const toggle = async () => {
    setSaving(true);
    setFailure("");
    try {
      await invoke("set_graph_enabled", {enabled: !graph.enabled});
      await refresh();
    } catch (e) {
      setFailure(String(e));
    } finally {
      setSaving(false);
    }
  };
  const active = graph.connected && graph.enabled && widget.capturing;
  const state = !graph.connected ? "No key" : !graph.enabled ? "Off" :
    !widget.capturing ? "Paused" : graph.failed ? "Check sync" :
    graph.pending ? graph.pending + " pending" : "On";
  return <details className="card graph">
    <summary>Supermemory graph <span className={active && !graph.failed ? "status active" : "status"}>{state}</span></summary>
    <p className="muted">Supermemory v5 links facts across activities. With capture and graph enabled, eligible saved and new activity syncs as summaries or text excerpts with source details.</p>
    <dl className="graph-counts">
      <div><dt>Uploaded</dt><dd>{graph.uploaded}</dd></div>
      <div><dt>Pending</dt><dd>{graph.pending}</dd></div>
      <div><dt>Excluded</dt><dd>{graph.excluded}</dd></div>
    </dl>
    <p className="muted">Local upload records · {graph.legacy} legacy · {graph.failed} failed. Supermemory processes uploads before they become searchable.</p>
    {!graph.connected && <p>Save a Supermemory key under API keys to connect.</p>}
    {active && graph.status && <p role="status">{graph.status}</p>}
    {graph.connected && <button disabled={saving} onClick={toggle}>
      {saving ? "Saving…" : graph.enabled ? "Turn off graph" : "Turn on graph"}
    </button>}
    <p className="muted">Turning off the graph stops new uploads and searches. Existing records remain subject to retention. Local recall and OpenRouter have separate controls.</p>
    <div className="bar"><div className="fill" style={{width: Math.min(100, widget.sm_usage_ratio * 100) + "%"}}/></div>
    <p className="muted">Estimated Supermemory budget used · {Math.round(widget.sm_usage_ratio * 100)}%</p>
    <section>
      <strong>How suggestions appear</strong>
      <p className="muted">When the screen settles, Second Memory checks local memories and searches the graph using visible context. A strong match can appear above with its source. Weak, stale and repeated suggestions are filtered.</p>
      {active && <p>{graph.search_status || "Waiting for a search"} · {widget.retrieved_count} matches</p>}
    </section>
    {failure && <p role="alert" className="warn">{failure}</p>}
  </details>;
}

function sourceHost(value?: string | null) {
  if (!value) return null;
  try {
    const url = new URL(value);
    if (["http:", "https:"].includes(url.protocol) && !url.username && !url.password) return url.host;
  } catch { return null; }
  return null;
}

const scenes = [
  ["Cold email", "Compose — Gmail", "New message. Cold outreach to clinics about patient intake. Send"],
  ["Picnic", "Compose — Gmail", "New message. Family picnic on Sunday. Send"],
  ["Birthday", "Birthday shopping for Maya", "Bakery menu and gift ideas"],
];
function RecallPreview() {
  const [title, setTitle] = useState(scenes[0][1]);
  const [text, setText] = useState(scenes[0][2]);
  const [hit, setHit] = useState<{memory: LocalMemory; reason: string} | null>();
  const [quiet, setQuiet] = useState("");
  const [busy, setBusy] = useState(false);
  const run = async (title:string, text:string, dismissed=false) => {
    setBusy(true);
    setTitle(title);
    setText(text);
    setHit(undefined);
    setQuiet("");
    try {
      const next = await invoke<{memory: LocalMemory; reason: string} | null>("preview_recall", { title, text, dismissed });
      setHit(next);
      if (!next) setQuiet(dismissed ? "Six hours later · Still quiet. Dismiss hides this topic for 24 hours." : "No suggestion. Neither memory matches strongly enough.");
    } catch { setQuiet("Could not run preview."); }
    finally {setBusy(false);}
  };
  const clear = () => {setHit(undefined); setQuiet("");};
  return <details className="card preview">
    <summary>Try a recommendation</summary>
    <p className="muted">This local demo remembers Atlas, a clinic project, and Maya’s birthday preference. Choose a screen or edit its visible text. Each run starts fresh and sends nothing.</p>
    <div className="row">{scenes.map(([label,t,s]) => <button key={label} disabled={busy} onClick={() => run(t,s)}>{label}</button>)}</div>
    <label>Window title<input disabled={busy} maxLength={150} value={title} onChange={e=>{clear();setTitle(e.target.value);}}/></label>
    <label>Visible text<textarea disabled={busy} maxLength={800} rows={3} value={text} onChange={e=>{clear();setText(e.target.value);}}/></label>
    <button disabled={busy} onClick={() => run(title,text)}>Check this screen</button>
    <div aria-live="polite">
      {hit && <MemoryCard key={hit.memory.id} memory={hit.memory} reason={hit.reason} onFeedback={()=>run(title,text,true)}/>}
      {quiet && <p className="insight">{quiet}</p>}
    </div>
  </details>;
}

function IntelligencePanel({state, refresh}: {
  state: Intelligence;
  refresh: () => Promise<void>;
}) {
  const [busy, setBusy] = useState("");
  const [result, setResult] = useState("");
  const [failure, setFailure] = useState("");
  const ready = state.has_key && !!state.model;
  const weights = Object.entries(state.learning);
  const run = async (action: "test_intelligence" | "set_intelligence" | "reset_learning") => {
    setBusy(action);
    setFailure("");
    setResult("");
    try {
      if (action === "test_intelligence") setResult(await invoke<string>(action));
      else if (action === "set_intelligence") await invoke(action, {enabled: !state.enabled});
      else await invoke(action);
      await refresh();
    } catch (e) {
      setFailure(String(e));
    } finally {
      setBusy("");
    }
  };
  return <details className="card intelligence">
    <summary>AI memory &amp; learning <span className={state.enabled ? "status active" : "status"}>{state.enabled ? "AI on" : "AI off"}</span></summary>
    <p className="muted">Enable AI memory to combine related details and suggest them when useful. This sends visible excerpts and relevant recent memories to your selected OpenRouter model. Local retention stays the same. Charges may apply.</p>
    <p><strong>{state.model || "No model selected"}</strong></p>
    {!ready && <p className="warn">{!state.has_key ? "Save an OpenRouter key under API keys." : "Choose a model under Model settings."}</p>}
    <div className="row">
      <button className={state.enabled ? "" : "copy"} disabled={!!busy || (!ready && !state.enabled)} onClick={() => run("set_intelligence")}>
        {state.enabled ? "Disable AI memory" : "Enable AI memory"}
      </button>
      <button disabled={!!busy || !ready} onClick={() => run("test_intelligence")}>
        {busy === "test_intelligence" ? "Testing…" : "Test with sample data"}
      </button>
    </div>
    <p className="muted">The test sends two sample requests, even while paused. No personal history is used. Model charges may apply.</p>
    <p className="muted">{state.used} of {state.limit} daily requests · {state.status}</p>
    {result && <p className="insight" role="status">{result}</p>}
    <section>
      <strong>Learned preferences</strong>
      <p className="muted">Useful raises a category’s priority. Less like this lowers it. At −2 the category is muted. Reset clears these ratings and keeps your memories.</p>
      {weights.map(([kind, score]) => <div key={kind} className="recall-top">
        <span>{kind}</span><strong>{score <= -2 ? "Muted" : score > 0 ? "+" + score : score}</strong>
      </div>)}
      {weights.length > 0 ? <button disabled={!!busy} onClick={() => run("reset_learning")}>Reset learning</button> : <p className="muted">No ratings yet.</p>}
    </section>
    {failure && <p className="warn" role="alert">{failure}</p>}
  </details>;
}

type Widget = {
  recall?: {memory: LocalMemory; reason: string; ai?: boolean} | null;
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

export default function App() {
  const [scrolled, setScrolled] = useState(false);
  useEffect(() => {
    const update = () => setScrolled(window.scrollY > 60);
    update();
    window.addEventListener("scroll", update, { passive: true });
    return () => window.removeEventListener("scroll", update);
  }, []);
  const [w, setW] = useState<Widget | null>(null);
  const [intelligence, setIntelligence] = useState<Intelligence | null>(null);
  const [deny, setDeny] = useState("");
  const [zen, setZen] = useState("");
  const [gemini, setGemini] = useState("");
  const [sm, setSm] = useState("");
  const [openrouter, setOpenrouter] = useState("");
  const [copied, setCopied] = useState("");

  const [models, setModels] = useState<OpenRouterModel[]>([]);
  const [selectedModel, setSelectedModel] = useState("");
  const [modelFilter, setModelFilter] = useState("");
  const [modelNotice, setModelNotice] = useState("");
  const [loadingModels, setLoadingModels] = useState(false);

  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");
  const [showSnapshots, setShowSnapshots] = useState(false);
  const [snapshots, setSnapshots] = useState<StoredSnapshot[]>([]);
  const [memories, setMemories] = useState<LocalMemory[]>([]);
  const [libraryOpen, setLibraryOpen] = useState(false);
  const [snapshotError, setSnapshotError] = useState(false);
  const refreshLibrary = useCallback(async () => {
    setMemories(await invoke<LocalMemory[]>("local_memories"));
  }, []);
  useEffect(() => {
    if (!libraryOpen) return;
    refreshLibrary();
    const timer = setInterval(refreshLibrary, 15000);
    return () => clearInterval(timer);
  }, [libraryOpen, refreshLibrary]);
  const refresh = useCallback(async () => {
    setW(await invoke<Widget>("widget_state"));
    setIntelligence(await invoke<Intelligence>("intelligence_status"));
  }, []);

  useEffect(() => {
    const report = (event: PromiseRejectionEvent) => {
      event.preventDefault();
      setError(String(event.reason));
    };
    window.addEventListener("unhandledrejection", report);
    refresh();
    invoke<AppConfig>("config")
      .then((config) => {
        const list: OpenRouterModel[] = (config.openrouter_models || []).map((m) => ({
          id: m.id,
          name: m.id,
          supports_images: m.supports_images,
        }));
        setModels(list);
        setSelectedModel(config.selected_openrouter_model || "");
      })
      .catch((e) => setError(String(e)));
    const t = setInterval(refresh, 2500);
    return () => { clearInterval(t); window.removeEventListener("unhandledrejection", report); };
  }, [refresh]);

  useEffect(() => {
    if (!showSnapshots) return;
    let live = true;
    const load = async () => {
      const list = await invoke<StoredSnapshot[]>("list_snapshots", {limit: 25}).catch(() => null);
      if (!live) return;
      setSnapshotError(!list);
      setSnapshots(list || []);
    };
    load();
    const timer = setInterval(load, 10000);
    return () => { live = false; clearInterval(timer); };
  }, [showSnapshots]);

  if (!w) return <main className="shell">{error || "Loading..."}</main>;

  const feedback = async (id: string, forget: boolean) => {
    await invoke("recall_feedback", {id, forget});
    if (libraryOpen) await refreshLibrary();
    await refresh();
  };

  const errors = (error || w.last_error) && (
    <div className="warn" role="alert">
      {error || w.last_error}
      <button onClick={async () => {
        if (!error) await invoke("clear_error");
        setError("");
        await refresh();
      }}>Dismiss</button>
    </div>
  );

  const saveKeys = async () => {
    await invoke("save_keys", {
      zen: zen.trim(),
      gemini: gemini.trim(),
      supermemory: sm.trim(),
      openrouter: openrouter.trim(),
    });
    setZen(""); setGemini(""); setSm(""); setOpenrouter("");
    setNotice("Keys saved.");
  };

  const settings = (
    <details className="card" open={!w.consented}>
      <summary>API keys</summary>
      <form onChange={() => setNotice("")} onSubmit={async event => {
        event.preventDefault();
        await saveKeys();
        await refresh();
      }}>
        <p className="muted">Windows protects saved keys with DPAPI. Leave a field blank to keep its current key.</p>
        <label>OpenCode Zen<input type="password" autoComplete="off" value={zen} onChange={e => setZen(e.target.value)} /></label>
        <label>Supermemory<input type="password" autoComplete="off" value={sm} onChange={e => setSm(e.target.value)} /></label>
        <p className="muted">Graph sync is on by default with a key. It can send saved and new activity excerpts, summaries and source details to Supermemory. Search uses visible context. Service limits and charges may apply.</p>
        <label>OpenRouter (optional)<input type="password" autoComplete="off" value={openrouter} onChange={e => setOpenrouter(e.target.value)} /></label>
        <label>Gemini (optional)<input type="password" autoComplete="off" value={gemini} onChange={e => setGemini(e.target.value)} /></label>
        <button disabled={!zen.trim() && !sm.trim() && !gemini.trim() && !openrouter.trim()}>Save keys</button>
        <span role="status">{notice}</span>
      </form>
    </details>
  );

  const chosenModel = models.find((m) => m.id === selectedModel);

  const chooseModel = async (id: string) => {
    if (!id) return;
    const chosen = models.find((m) => m.id === id);
    try {
      await invoke("set_openrouter_model", { modelId: id, supportsImages: !!chosen?.supports_images });
      setSelectedModel(id);
      setModelNotice("Saved. Applies to the next AI request.");
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  };

  const filterQuery = modelFilter.trim().toLowerCase();
  const visibleModels = filterQuery
    ? models.filter(
        (m) => m.id.toLowerCase().includes(filterQuery) || m.name.toLowerCase().includes(filterQuery),
      )
    : models;
  // Keep the currently selected model selectable even if it is filtered out or came from config.
  const pickerModels =
    selectedModel && !visibleModels.some((m) => m.id === selectedModel)
      ? [{ id: selectedModel, name: chosenModel?.name ?? selectedModel, supports_images: chosenModel?.supports_images ?? false }, ...visibleModels]
      : visibleModels;

  const modelPicker = (
    <section className="card model-picker">
      <h2>OpenRouter model</h2>
      <p className="muted">
        Saving an OpenRouter key enables its default model unless you select another. Charges may apply. Other configured providers can receive requests if it fails.
      </p>
      <div className="row">
        <input
          type="text"
          value={modelFilter}
          onChange={(e) => setModelFilter(e.target.value)}
          placeholder="Filter models"
          aria-label="Filter OpenRouter models"
        />
        <button
          disabled={loadingModels}
          onClick={async () => {
            setLoadingModels(true);
            setModelNotice("");
            try {
              const list = await invoke<OpenRouterModel[]>("fetch_openrouter_models");
              setModels(list);
              setModelNotice(list.length ? `Loaded ${list.length} models.` : "No text models returned.");
            } catch (e) {
              setError(String(e));
            } finally {
              setLoadingModels(false);
            }
          }}
        >
          {loadingModels ? "Loading..." : "Load OpenRouter models"}
        </button>
      </div>
      <select
        value={selectedModel}
        aria-label="OpenRouter model"
        onChange={(e) => { void chooseModel(e.target.value); }}
      >
        {!selectedModel ? <option value="">{models.length ? "Choose a model" : "No models loaded"}</option> : null}
        {pickerModels.map((m) => (
          <option key={m.id} value={m.id}>{modelLabel(m)}</option>
        ))}
      </select>
      <p className="muted">
        {models.length ? `${models.length} model${models.length === 1 ? "" : "s"} loaded` : "No models loaded yet"}
        {chosenModel?.context_length ? ` · selected context ${chosenModel.context_length} tokens` : ""}
      </p>
      <span role="status">{modelNotice}</span>
    </section>
  );

  if (!w.consented) {
    return (
      <main className="shell">
        <h1>Second Memory</h1>
        {errors}
        <p>
          After you consent, this app captures visible text from the foreground window and
          browser pages, using OCR when needed. It remembers useful details locally
          and suggests them as you work. With API keys configured, captured text can also
          go to Supermemory and your model providers. Paid models can incur charges.
        </p>
        <p className="warn">
          The app skips input controls. Passwords or OTPs that are
          visible as pixels can still appear in OCR. Free LLM endpoints may train on
          submitted screen text. Local recall needs no API keys.
        </p>
        <button
          onClick={async () => {
            if (zen.trim() || sm.trim() || gemini.trim() || openrouter.trim()) await saveKeys();
            await invoke("consent");
            await refresh();
          }}
        >
          I understand — start capturing
        </button>
        {settings}
        {modelPicker}
      </main>
    );
  }

  return (
    <main className="shell" style={{ overflowAnchor: scrolled ? "auto" : "none" }}>
      <header>
        {scrolled && (w.recall || w.suggestion)
          ? <button style={{ marginRight: "auto" }} onClick={() => window.scrollTo(0, 0)}>↑ View suggestion</button>
          : <strong>Second Memory</strong>}
        <span className={w.capturing ? "status active" : "status"}>{w.capturing ? "Capturing" : "Paused"}</span>
        <button onClick={async () => { await invoke("set_paused", { paused: w.capturing }); await refresh(); }}>
          {w.capturing ? "Pause" : "Resume"}
        </button>
      </header>
      <div className="recall-slot" aria-live="polite" aria-atomic="true">
        {w.recall && <MemoryCard key={w.recall.memory.id} memory={w.recall.memory} reason={w.recall.reason} ai={w.recall.ai}
          onRate={async useful => {
            await invoke("rate_recall", {id: w.recall!.memory.id, useful});
            await refresh();
          }}
          onFeedback={forget => feedback(w.recall!.memory.id, forget)} />}
      </div>
      {!w.recall && w.suggestion ? (
        <section className="card cloud-recall" aria-live="polite">
          <div className="recall-top">
            <strong className="eyebrow">Supermemory graph</strong>
            <button className="quiet" onClick={() => invoke("feedback", {kind: "not_now",memoryId: w.suggestion!.memory_id}).then(refresh)}>Dismiss</button>
          </div>
          <p>{w.suggestion.text}</p>
          <p className="reason">{w.suggestion.why_now}</p>
          <p className="source-line">
            {w.suggestion.judged ? "AI reviewed" : "Search match"}
            {w.suggestion.source_date && " · " + formatWhen(w.suggestion.source_date)}
            <span>{w.suggestion.source_label || sourceHost(w.suggestion.open_url) || "Memory " + w.suggestion.memory_id}</span>
          </p>
          <div className="row">
            {sourceHost(w.suggestion.open_url) ? (
              <button onClick={() => invoke("open_source", { url: w.suggestion!.open_url })}>Open source</button>
            ) : null}
            {w.suggestion.copy_value ? (
              <button
                onClick={async () => {
                  const v = await invoke<string>("copy_value", { value: w.suggestion!.copy_value });
                  await navigator.clipboard.writeText(v);
                  setCopied("Copied");
                }}
              >
                Copy
              </button>
            ) : null}
          </div>
          <div className="row">
            {["useful", "wrong", "stale", "forget"].map((k) => (
              <button key={k} onClick={() => invoke("feedback", { kind: k, memoryId: w.suggestion!.memory_id }).then(refresh)}>
                {k === "stale" ? "Outdated" : k === "forget" ? "Hide on device" : k[0].toUpperCase() + k.slice(1)}
              </button>
            ))}
          </div>
          {w.suggestion.source_id?.startsWith("graph:") && w.suggestion.source_label &&
            <details key={w.suggestion.memory_id}>
              <summary>Remove graph source</summary>
              <p className="muted">Permanently delete this graph document and its derived knowledge from Supermemory. Local snapshots and separate legacy documents stay.</p>
              <button onClick={async () => {
                try {
                  await invoke("remove_graph_source", {memoryId: w.suggestion!.memory_id, sourceId: w.suggestion!.source_id});
                  await refresh();
                } catch (e) {setError(String(e));}
              }}>Delete graph document</button>
            </details>}
          {copied ? <p className="muted">{copied}</p> : null}
        </section>
      ) : null}

      {errors}
      {intelligence?.graph && <GraphPanel graph={intelligence.graph} widget={w} refresh={refresh}/>}
      <RecallPreview/>
      <details className="card library" onToggle={e => setLibraryOpen(e.currentTarget.open)}>
        <summary>Local memories</summary>
        <p className="muted">Grouped from your recent work and everyday activity on this device. Dismiss hides a suggestion for a day.</p>
        {memories.length === 0 && <p className="muted">Projects, decisions, preferences and plans will appear here as you work.</p>}
        {memories.map(memory => <MemoryCard key={memory.id} memory={memory}
          onFeedback={forget => feedback(memory.id, forget)} />)}
      </details>
      {settings}
      <details className="card"><summary>Model settings</summary>{modelPicker}</details>
      {intelligence && <IntelligencePanel state={intelligence} refresh={refresh}/>}
      <p className="muted">{w.provider === "none" ? "Local recall" : w.provider} · {w.quota_note || "Ready"}</p>
      <section className="card">
        <p>
          <strong>{w.now_app || "—"}</strong>
          {w.now_title ? ` · ${w.now_title}` : ""}
        </p>
        <p className="muted">{w.capture_note || "No capture yet"}</p>
        <p className="muted">
          {w.episodes_stored} stored episode{w.episodes_stored === 1 ? "" : "s"}
          {" · "}{w.retrieved_count} Supermemory matches
          {w.last_capture_at ? ` · last tick ${w.last_capture_at}` : ""}
        </p>
      </section>

      <details className="card" onToggle={e => setShowSnapshots(e.currentTarget.open)}>
        <summary>Stored snapshots</summary>
        {snapshotError && <p className="warn" role="alert">Unable to read stored snapshots. Retrying automatically.</p>}
        {!snapshotError && snapshots.length === 0 ? (
          <p className="muted">No snapshots stored yet. Captured activity will appear here after it is saved.</p>
        ) : null}
        {snapshots.map((s) => (
          <div key={s.id} className="card snapshot">
            <div className="snapshot-head">
              <strong>{s.app || "Unknown app"}</strong>
              <span className="muted">{formatWhen(s.started_at)}</span>
            </div>
            {s.window_title ? <p className="snapshot-title">{s.window_title}</p> : null}
            {s.domain || s.url ? <p className="muted snapshot-source">{s.domain || s.url}</p> : null}
            {s.summary || s.excerpt ? (
              <p className="snapshot-desc">{s.summary || s.excerpt}</p>
            ) : (
              <p className="muted">No text description captured.</p>
            )}
            <p className="muted">
              {s.chars} char{s.chars === 1 ? "" : "s"} captured
              {" · "}
              {s.ingested ? "uploaded to Supermemory" : "stored locally"}
              {!s.summary && " · no AI summary"}
            </p>
          </div>
        ))}
      </details>

      <section>
        <h2>Reminders</h2>
        {w.reminders.length === 0 ? <p className="muted">None</p> : null}
        {w.reminders.map((r) => (
          <div key={r.id} className="row">
            <span>{r.text} · {r.when_iso}</span>
            <button onClick={() => invoke("undo_reminder", { id: r.id }).then(refresh)}>Undo</button>
          </div>
        ))}
      </section>

      <section hidden={w.pending_contracts.length === 0}>
        <h2>Suggested cloud memories</h2>
        {w.pending_contracts.map((c, i) => (
          <div key={i} className="card">
            <p>{c.content}</p>
            <button
              onClick={() =>
                invoke("approve_memory", {
                  content: c.content,
                  kind: c.kind,
                  confidence: c.confidence,
                  triggers: c.triggers,
                }).then(refresh)
              }
            >
              Approve into graph
            </button>
          </div>
        ))}
      </section>

      <section>
        <h2>Optional denylist</h2>
        <div className="row">
          <input value={deny} onChange={(e) => setDeny(e.target.value)} placeholder="app or domain" />
          <button onClick={() => invoke("add_denylist", { entry: deny }).then(() => { setDeny(""); refresh(); })}>Add</button>
        </div>
        {w.denylist.map((e) => (
          <div key={e} className="row">
            <span>{e}</span>
            <button onClick={() => invoke("remove_denylist", { entry: e }).then(refresh)}>Remove</button>
          </div>
        ))}
      </section>
    </main>
  );
}
