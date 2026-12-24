import { FormEvent, useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { nimbus } from "../nimbus";
import { NimbusLive } from "./NimbusLive";
import {
  IconBack,
  IconBell,
  IconCheck,
  IconChevR,
  IconCloud,
  IconCopy,
  IconDots,
  IconGear,
  IconPause,
  IconPlay,
  IconX,
} from "../icons";
import {
  cardFromWidget,
  copyContext,
  formatWhen,
  kindLabel,
  modelLabel,
  oneLine,
  sourceHost,
  type AppConfig,
  type Candidate,
  type Intelligence,
  type LocalMemory,
  type MemorySource,
  type OpenRouterModel,
  type StoredSnapshot,
  type SuggestionCard,
  type Widget,
} from "../types";

type Tab = "home" | "local" | "snapshots" | "reminders" | "cloud";
type Screen = "panel" | "settings";

async function copyCard(card: SuggestionCard) {
  if (card.copyValue) {
    const v = await invoke<string>("copy_value", { value: card.copyValue });
    await navigator.clipboard.writeText(v);
  } else {
    await navigator.clipboard.writeText(card.copyText);
  }
}

function SourceLine({ source }: { source: MemorySource }) {
  return (
    <div className="srcl">
      {source.title || source.app} · {formatWhen(source.at)}
      <span>{source.url || source.app}</span>
    </div>
  );
}

function MemoryCard({
  memory,
  onFeedback,
}: {
  memory: LocalMemory;
  onFeedback: (forget: boolean) => Promise<void>;
}) {
  const [copied, setCopied] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [open, setOpen] = useState(false);
  const [latest, ...history] = memory.sources;
  const purpose =
    memory.kind === "Project" && latest && !latest.overview
      ? history.find((s) => s.overview)
      : undefined;
  const next = latest && /next step/i.test(latest.detail) ? latest : undefined;
  return (
    <article className="mem2" aria-label={memory.name}>
      <div className="eyebrow">
        {memory.kind} · seen {memory.observations} {memory.observations === 1 ? "time" : "times"}
      </div>
      <h3>{memory.name}</h3>
      {memory.insight && (
        <div className="insight">
          <div className="eyebrow">AI summary</div>
          <p>{memory.insight}</p>
        </div>
      )}
      {purpose && (
        <>
          <p>{purpose.detail}</p>
          <SourceLine source={purpose} />
        </>
      )}
      {next ? (
        <>
          <p>
            <b>Next step</b>: {next.detail.replace(/^next step\s*[:.]?\s*/i, "")}
          </p>
          <SourceLine source={next} />
        </>
      ) : latest && latest !== purpose ? (
        <>
          <p>{latest.detail}</p>
          <SourceLine source={latest} />
        </>
      ) : null}
      {history.length > 0 && (
        <>
          <button className={open ? "earlier open" : "earlier"} onClick={() => setOpen((v) => !v)}>
            <IconChevR /> Earlier sources ({history.length})
          </button>
          {open && (
            <div className="hist">
              {history.map((source) => (
                <div key={source.episode_id}>
                  <p>{source.detail}</p>
                  <SourceLine source={source} />
                </div>
              ))}
            </div>
          )}
        </>
      )}
      <div className="rowb">
        <button
          className="bpill sm"
          onClick={async () => {
            await navigator.clipboard.writeText(copyContext(memory));
            setCopied(true);
          }}
        >
          {copied ? "Copied" : "Copy details"}
        </button>
        <button className="quiet" onClick={() => setConfirm((v) => !v)}>
          {confirm ? "Cancel" : "Forget"}
        </button>
      </div>
      {confirm && (
        <div className="warn">
          <p>
            Remove this local memory? Snapshots and cloud records stay unchanged. New captures may
            create it again.
          </p>
          <div className="rowb">
            <button className="bpill sm" onClick={() => void onFeedback(true)}>
              Forget local memory
            </button>
          </div>
        </div>
      )}
    </article>
  );
}

function SuggestionBody({
  card,
  refresh,
  setError,
}: {
  card: SuggestionCard;
  refresh: () => Promise<void>;
  setError: (e: string) => void;
}) {
  const [copied, setCopied] = useState(false);
  const [overflow, setOverflow] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const say =
    card.kind === "local"
      ? <>I think <em>{card.title}</em> fits here</>
      : <>I found something that might help</>;
  const dismiss = async () => {
    if (card.kind === "local") await invoke("recall_feedback", { id: card.memoryId, forget: false });
    else await invoke("feedback", { kind: "not_now", memoryId: card.memoryId });
    await refresh();
  };
  return (
    <div className="sug">
      <div className="top">
        <span className="lbl">{card.ai ? "AI suggestion · Current suggestion" : "Current suggestion"}</span>
        <button className="dis" onClick={() => void dismiss()}>
          Dismiss
        </button>
      </div>
      <h2>{card.title}</h2>
      <div className="one">{card.subtitle}</div>
      <div className="say">{say}</div>
      <div className="kv">
        {card.whyNow && (
          <div>
            <b>Why now</b> · {card.whyNow}
          </div>
        )}
        {card.nextStep && (
          <div>
            <b>Next step</b> · {card.nextStep}
          </div>
        )}
      </div>
      {card.sourceLine && (
        <div className="src">
          {card.sourceLine}
          {card.earlier ? (
            <>
              {" · "}
              <u>{card.earlier} earlier source{card.earlier === 1 ? "" : "s"}</u>
            </>
          ) : null}
        </div>
      )}
      <div className="acts">
        <button
          className="bpill"
          onClick={async () => {
            await copyCard(card);
            setCopied(true);
          }}
        >
          <IconCopy /> {copied ? "Copied" : "Copy details"}
        </button>
        {card.kind === "local" && (
          <>
            <button
              className="obtn"
              onClick={() => invoke("rate_recall", { id: card.memoryId, useful: true }).then(refresh)}
            >
              Useful
            </button>
            <button
              className="obtn"
              onClick={() => invoke("rate_recall", { id: card.memoryId, useful: false }).then(refresh)}
            >
              Less like this
            </button>
          </>
        )}
        {card.kind === "cloud" && (
          <>
            <button className="obtn" onClick={() => invoke("feedback", { kind: "useful", memoryId: card.memoryId }).then(refresh)}>
              Useful
            </button>
            <button className="obtn" onClick={() => invoke("feedback", { kind: "wrong", memoryId: card.memoryId }).then(refresh)}>
              Less like this
            </button>
          </>
        )}
        <button className="ib dots" aria-label="More" onClick={() => setOverflow((v) => !v)}>
          <IconDots />
        </button>
      </div>
      {overflow && (
        <div className="menu ui sug-menu">
          {sourceHost(card.openUrl) && (
            <button className="mi" onClick={() => invoke("open_source", { url: card.openUrl })}>
              Open source
            </button>
          )}
          {card.kind === "cloud" && (
            <>
              <button className="mi" onClick={() => invoke("feedback", { kind: "stale", memoryId: card.memoryId }).then(refresh)}>
                Outdated
              </button>
              <button className="mi" onClick={() => invoke("feedback", { kind: "forget", memoryId: card.memoryId }).then(refresh)}>
                Hide on device
              </button>
            </>
          )}
          {card.sourceId?.startsWith("graph:") && card.sourceLabel && (
            <button
              className="mi"
              onClick={() => {
                setOverflow(false);
                setConfirmDelete(true);
              }}
            >
              Delete graph document
            </button>
          )}
          <button className="mi" onClick={() => setOverflow(false)}>
            Close
          </button>
        </div>
      )}
      {confirmDelete && (
        <div className="warn">
          <p>
            Permanently delete this graph document and its derived knowledge from Supermemory?
            Local snapshots and separate legacy documents stay.
          </p>
          <div className="rowb">
            <button
              className="bpill sm"
              onClick={async () => {
                try {
                  await invoke("remove_graph_source", { memoryId: card.memoryId, sourceId: card.sourceId });
                  setConfirmDelete(false);
                  await refresh();
                } catch (e) {
                  setError(String(e));
                }
              }}
            >
              Delete graph document
            </button>
            <button className="quiet" onClick={() => setConfirmDelete(false)}>
              Cancel
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function CompactStrip({ card }: { card: SuggestionCard }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="strip">
      <div className="t">
        <span className="lbl">Current suggestion</span>
        <b>{card.title}</b>
        <span className="one">{card.subtitle}</span>
      </div>
      <button
        className="cpb"
        title="Copy details"
        onClick={async () => {
          await copyCard(card);
          setCopied(true);
        }}
      >
        {copied ? <IconCheck size={16} /> : <IconCopy size={14} />}
      </button>
    </div>
  );
}

function SettingsView({
  w,
  intelligence,
  refresh,
  setError,
}: {
  w: Widget;
  intelligence: Intelligence | null;
  refresh: () => Promise<void>;
  setError: (e: string) => void;
}) {
  const [zen, setZen] = useState("");
  const [gemini, setGemini] = useState("");
  const [sm, setSm] = useState("");
  const [openrouter, setOpenrouter] = useState("");
  const [notice, setNotice] = useState("");
  const [deny, setDeny] = useState("");
  const [models, setModels] = useState<OpenRouterModel[]>([]);
  const [selectedModel, setSelectedModel] = useState("");
  const [modelFilter, setModelFilter] = useState("");
  const [modelNotice, setModelNotice] = useState("");
  const [loadingModels, setLoadingModels] = useState(false);
  const [busy, setBusy] = useState("");
  const [testResult, setTestResult] = useState("");
  const [title, setTitle] = useState("Compose — Gmail");
  const [text, setText] = useState("New message. Cold outreach to clinics about patient intake. Send");
  const [hit, setHit] = useState<{ memory: LocalMemory; reason: string } | null>();
  const [quiet, setQuiet] = useState("");
  const runPreview = async (t: string, txt: string, dismissed = false) => {
    setHit(undefined);
    setQuiet("");
    try {
      const next = await invoke<{ memory: LocalMemory; reason: string } | null>("preview_recall", {
        title: t,
        text: txt,
        dismissed,
      });
      setHit(next);
      if (!next)
        setQuiet(
          dismissed
            ? "Six hours later · Still quiet. Dismiss hides this topic for 24 hours."
            : "No suggestion. Neither memory matches strongly enough.",
        );
    } catch {
      setQuiet("Could not run preview.");
    }
  };

  useEffect(() => {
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
  }, [setError]);

  const saveKeys = async (event: FormEvent) => {
    event.preventDefault();
    await invoke("save_keys", {
      zen: zen.trim(),
      gemini: gemini.trim(),
      supermemory: sm.trim(),
      openrouter: openrouter.trim(),
    });
    setZen("");
    setGemini("");
    setSm("");
    setOpenrouter("");
    setNotice("Keys saved.");
    await refresh();
  };

  const chosenModel = models.find((m) => m.id === selectedModel);
  const filterQuery = modelFilter.trim().toLowerCase();
  const visibleModels = filterQuery
    ? models.filter(
        (m) => m.id.toLowerCase().includes(filterQuery) || m.name.toLowerCase().includes(filterQuery),
      )
    : models;
  const pickerModels =
    selectedModel && !visibleModels.some((m) => m.id === selectedModel)
      ? [{ id: selectedModel, name: chosenModel?.name ?? selectedModel, supports_images: chosenModel?.supports_images ?? false }, ...visibleModels]
      : visibleModels;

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

  const graph = intelligence?.graph;
  const ready = !!intelligence?.has_key && !!intelligence.model;
  const weights = intelligence ? Object.entries(intelligence.learning) : [];

  return (
    <>
      <div className="setrow">
        <div className="t">
          <b>Capture</b>
          <span>
            <span className={w.capturing ? "dotst" : "dotst off"} />
            {w.capturing ? "Capturing your screen text" : "Paused — nothing is being saved"}
          </span>
        </div>
        <button
          className="obtn"
          onClick={() => invoke("set_paused", { paused: w.capturing }).then(refresh)}
        >
          {w.capturing ? <><IconPause /> Pause capture</> : <><IconPlay /> Resume</>}
        </button>
      </div>

      <form className="sec" onSubmit={saveKeys} onChange={() => setNotice("")}>
        <h4>
          API keys<span className="r">Saved with Windows DPAPI</span>
        </h4>
        <div className="sub">Leave a field blank to keep its current key.</div>
        <div className="fgrid">
          <div className="fld">
            <label>OpenCode Zen</label>
            <input type="password" autoComplete="off" value={zen} onChange={(e) => setZen(e.target.value)} />
          </div>
          <div className="fld">
            <label>Supermemory</label>
            <input type="password" autoComplete="off" value={sm} onChange={(e) => setSm(e.target.value)} />
          </div>
          <div className="fld">
            <label>OpenRouter (optional)</label>
            <input type="password" autoComplete="off" value={openrouter} onChange={(e) => setOpenrouter(e.target.value)} />
          </div>
          <div className="fld">
            <label>Gemini (optional)</label>
            <input type="password" autoComplete="off" value={gemini} onChange={(e) => setGemini(e.target.value)} />
          </div>
        </div>
        <div className="sub" style={{ marginTop: 8 }}>
          Graph sync is on by default with a key. It can send saved and new activity excerpts,
          summaries and source details to Supermemory. Search uses visible context. Service limits
          and charges may apply.
        </div>
        <div className="rowb">
          <button className="obtn" disabled={!zen.trim() && !sm.trim() && !gemini.trim() && !openrouter.trim()}>
            Save keys
          </button>
          <span className="muted" role="status">{notice}</span>
        </div>
      </form>

      <section className="sec">
        <h4>
          Model
          <span className="r">{models.length ? `${models.length} models loaded` : "No models loaded"}</span>
        </h4>
        <div className="sub">
          OpenRouter model. Charges may apply. Other configured providers can receive requests if it
          fails.
        </div>
        <div className="rowb">
          <input
            className="inp-full"
            style={{ flex: "0 0 130px", color: "#a39a8a" }}
            value={modelFilter}
            onChange={(e) => setModelFilter(e.target.value)}
            placeholder="Filter models"
            aria-label="Filter OpenRouter models"
          />
          <button
            className="obtn"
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
        <div className="rowb" style={{ marginTop: 8 }}>
          <select
            className="inp-full"
            value={selectedModel}
            aria-label="OpenRouter model"
            onChange={(e) => void chooseModel(e.target.value)}
          >
            {!selectedModel ? <option value="">{models.length ? "Choose a model" : "No models loaded"}</option> : null}
            {pickerModels.map((m) => (
              <option key={m.id} value={m.id}>{modelLabel(m)}</option>
            ))}
          </select>
        </div>
        <div className="sub" style={{ marginTop: 8 }}>
          {chosenModel?.context_length ? `Selected context ${chosenModel.context_length} tokens` : "Saving an OpenRouter key enables its default model unless you select another."}
        </div>
        <span className="muted" role="status">{modelNotice}</span>
      </section>

      <section className="sec">
        <h4>Optional denylist</h4>
        <div className="rowb" style={{ marginTop: 8 }}>
          <input
            className="inp-full"
            value={deny}
            onChange={(e) => setDeny(e.target.value)}
            placeholder="app or domain"
          />
          <button
            className="obtn"
            onClick={() => invoke("add_denylist", { entry: deny }).then(() => { setDeny(""); refresh(); })}
          >
            Add
          </button>
        </div>
        <div className="chips">
          {w.denylist.map((entry) => (
            <span className="chip" key={entry}>
              {entry}
              <button aria-label={`Remove ${entry}`} onClick={() => invoke("remove_denylist", { entry }).then(refresh)}>
                <IconX size={9} />
              </button>
            </span>
          ))}
        </div>
      </section>

      {graph && (
        <section className="sec">
          <h4>
            Supermemory graph
            <span className="r">
              {!graph.connected ? "No key" : !graph.enabled ? "Off" : !w.capturing ? "Paused" : graph.failed ? "Check sync" : graph.pending ? `${graph.pending} pending` : "On"}
            </span>
          </h4>
          <div className="sub">
            Supermemory v5 links facts across activities. With capture and graph enabled, eligible
            saved and new activity syncs as summaries or text excerpts with source details.
          </div>
          <dl className="graph-counts">
            <div><dt>Uploaded</dt><dd>{graph.uploaded}</dd></div>
            <div><dt>Pending</dt><dd>{graph.pending}</dd></div>
            <div><dt>Excluded</dt><dd>{graph.excluded}</dd></div>
          </dl>
          <div className="sub">Local upload records · {graph.legacy} legacy · {graph.failed} failed.</div>
          {graph.connected && (
            <div className="rowb">
              <button className="obtn" onClick={() => invoke("set_graph_enabled", { enabled: !graph.enabled }).then(refresh)}>
                {graph.enabled ? "Turn off graph" : "Turn on graph"}
              </button>
            </div>
          )}
          <div className="bar"><div className="fill" style={{ width: Math.min(100, w.sm_usage_ratio * 100) + "%" }} /></div>
          <div className="sub">Estimated Supermemory budget used · {Math.round(w.sm_usage_ratio * 100)}%</div>
          {graph.connected && graph.enabled && w.capturing && (
            <div className="sub">{graph.search_status || "Waiting for a search"} · {w.retrieved_count} matches</div>
          )}
        </section>
      )}

      {intelligence && (
        <section className="sec">
          <h4>
            AI memory &amp; learning
            <span className="r">{intelligence.enabled ? "AI on" : "AI off"}</span>
          </h4>
          <div className="sub">
            Enable AI memory to combine related details and suggest them when useful. This sends
            visible excerpts and relevant recent memories to your selected OpenRouter model.
          </div>
          <p style={{ marginTop: 8 }}><strong>{intelligence.model || "No model selected"}</strong></p>
          {!ready && (
            <div className="warn">
              <p>{!intelligence.has_key ? "Save an OpenRouter key under API keys." : "Choose a model under Model."}</p>
            </div>
          )}
          <div className="rowb">
            <button
              className={intelligence.enabled ? "obtn" : "bpill sm"}
              disabled={!!busy || (!ready && !intelligence.enabled)}
              onClick={async () => {
                setBusy("set");
                try {
                  await invoke("set_intelligence", { enabled: !intelligence.enabled });
                  await refresh();
                } catch (e) {
                  setError(String(e));
                } finally {
                  setBusy("");
                }
              }}
            >
              {intelligence.enabled ? "Disable AI memory" : "Enable AI memory"}
            </button>
            <button
              className="obtn"
              disabled={!!busy || !ready}
              onClick={async () => {
                setBusy("test");
                setTestResult("");
                try {
                  setTestResult(await invoke<string>("test_intelligence"));
                  await refresh();
                } catch (e) {
                  setError(String(e));
                } finally {
                  setBusy("");
                }
              }}
            >
              {busy === "test" ? "Testing…" : "Test with sample data"}
            </button>
          </div>
          <div className="sub">{intelligence.used} of {intelligence.limit} daily requests · {intelligence.status}</div>
          {testResult && <div className="insight"><p>{testResult}</p></div>}
          <div className="sub" style={{ marginTop: 10 }}>
            Useful raises a category’s priority. Less like this lowers it. At −2 the category is muted.
          </div>
          {weights.map(([kind, score]) => (
            <div key={kind} className="learn-row">
              <span>{kind}</span>
              <strong>{score <= -2 ? "Muted" : score > 0 ? "+" + score : score}</strong>
            </div>
          ))}
          {weights.length > 0 ? (
            <button className="obtn" disabled={!!busy} onClick={() => invoke("reset_learning").then(refresh)}>
              Reset learning
            </button>
          ) : (
            <div className="sub">No ratings yet.</div>
          )}
        </section>
      )}

      <section className="sec preview-box">
        <h4>Try a recommendation</h4>
        <div className="sub">
          This local demo remembers Atlas, a clinic project, and Maya’s birthday preference. Each run
          starts fresh and sends nothing.
        </div>
        <div className="rowb">
          {[
            ["Cold email", "Compose — Gmail", "New message. Cold outreach to clinics about patient intake. Send"],
            ["Picnic", "Compose — Gmail", "New message. Family picnic on Sunday. Send"],
            ["Birthday", "Birthday shopping for Maya", "Bakery menu and gift ideas"],
          ].map(([label, t, s]) => (
            <button
              key={label}
              className="obtn"
              onClick={() => {
                setTitle(t);
                setText(s);
                void runPreview(t, s);
              }}
            >
              {label}
            </button>
          ))}
        </div>
        <label>
          Window title
          <input maxLength={150} value={title} onChange={(e) => { setHit(undefined); setTitle(e.target.value); }} />
        </label>
        <label>
          Visible text
          <textarea maxLength={800} rows={3} value={text} onChange={(e) => { setHit(undefined); setText(e.target.value); }} />
        </label>
        <button
          className="obtn"
          onClick={() => void runPreview(title, text)}
        >
          Check this screen
        </button>
        {hit && (
          <div className="insight" style={{ marginTop: 10 }}>
            <div className="eyebrow">{hit.memory.kind}</div>
            <p>
              <strong>{hit.memory.name}</strong> — {hit.reason}
            </p>
            <div className="rowb" style={{ marginTop: 8 }}>
              <button className="obtn" onClick={() => void runPreview(title, text, true)}>
                Dismiss
              </button>
            </div>
          </div>
        )}
        {quiet && <p className="insight" style={{ marginTop: 8 }}>{quiet}</p>}
      </section>

      <section className="sec">
        <h4>This device</h4>
        <div className="sub">
          {w.provider === "none" ? "Local recall" : w.provider} · {w.quota_note || "Ready"}
        </div>
        <p style={{ marginTop: 8 }}>
          <strong>{w.now_app || "—"}</strong>
          {w.now_title ? ` · ${w.now_title}` : ""}
        </p>
        <div className="sub">{w.capture_note || "No capture yet"}</div>
        <div className="sub">
          {w.episodes_stored} stored episode{w.episodes_stored === 1 ? "" : "s"}
          {" · "}{w.retrieved_count} Supermemory matches
          {w.last_capture_at ? ` · last tick ${w.last_capture_at}` : ""}
        </div>
      </section>
    </>
  );
}

export function Panel({
  w,
  intelligence,
  refresh,
  error,
  onDismissError,
  setError,
}: {
  w: Widget;
  intelligence: Intelligence | null;
  refresh: () => Promise<void>;
  error: string;
  onDismissError: () => void;
  setError: (e: string) => void;
}) {
  const [screen, setScreen] = useState<Screen>(() =>
    (window as Window & { __NIMBUS_OPEN?: string }).__NIMBUS_OPEN === "settings" ? "settings" : "panel",
  );
  // The panel window is destroyed when closed, so remember the tab across opens.
  const [tab, setTabState] = useState<Tab>(() => {
    try {
      const saved = localStorage.getItem("nimbus.panel.tab");
      return saved === "local" || saved === "snapshots" || saved === "reminders" || saved === "cloud" ? saved : "home";
    } catch {
      return "home";
    }
  });
  const setTab = (next: Tab) => {
    try {
      localStorage.setItem("nimbus.panel.tab", next);
    } catch {
      /* storage unavailable */
    }
    setTabState(next);
  };
  const [headerMenu, setHeaderMenu] = useState(false);
  const [memories, setMemories] = useState<LocalMemory[]>([]);
  const [snapshots, setSnapshots] = useState<StoredSnapshot[]>([]);
  const [snapshotError, setSnapshotError] = useState(false);

  useEffect(() => {
    let gone = false;
    const un = listen<string>("nimbus-open", (event) => {
      if (gone) return;
      if (event.payload === "settings") {
        setScreen("settings");
        setHeaderMenu(false);
      } else {
        setScreen("panel");
        setTab("home");
      }
    });
    return () => {
      gone = true;
      void un.then((f) => f());
    };
  }, []);

  const loadLibrary = useCallback(async () => {
    setMemories(await invoke<LocalMemory[]>("local_memories"));
  }, []);

  useEffect(() => {
    if (screen !== "panel") return;
    loadLibrary();
    const timer = setInterval(() => {
      if (!document.hidden) void loadLibrary();
    }, 15000);
    return () => clearInterval(timer);
  }, [screen, loadLibrary]);

  useEffect(() => {
    if (tab !== "snapshots") return;
    let live = true;
    const load = async () => {
      const list = await invoke<StoredSnapshot[]>("list_snapshots", { limit: 25 }).catch(() => null);
      if (!live) return;
      setSnapshotError(!list);
      setSnapshots(list || []);
    };
    load();
    const timer = setInterval(() => {
      if (!document.hidden) void load();
    }, 10000);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [tab]);

  const card = cardFromWidget(w);
  const paused = !w.capturing;
  const settings = screen === "settings";

  const title = settings ? (
    <>Your <em>settings</em></>
  ) : paused ? (
    <>Shh, I'm <em>napping</em></>
  ) : (
    <>Hi, I'm <em>Nimbus</em></>
  );
  const sub = settings
    ? "Capture, keys, model and denylist"
    : paused
      ? "Nothing is being saved right now"
      : "I remember things for you";
  const status = paused ? "Paused" : "Capturing";

  const feedback = async (id: string, forget: boolean) => {
    await invoke("recall_feedback", { id, forget });
    await loadLibrary();
    await refresh();
  };

  const counts = {
    reminders: w.reminders.filter((r) => !r.undone).length,
    cloud: w.pending_contracts.length,
  };

  const tabBtn = (id: Tab, label: string, count?: number) => (
    <button
      className={tab === id || (tab === "home" && id === "local") ? "on" : ""}
      onClick={() => setTab(id === "local" && tab === "home" ? "local" : id)}
    >
      {label}
      {count ? <i>{count}</i> : null}
    </button>
  );

  return (
    <div className="panel-root">
      <div className={`panel ui grid-bg${settings ? " set" : ""}${paused && !settings ? " sleep" : ""}`}>
        <div className="phd">
          <NimbusLive
            className="ch"
            pose={settings ? "p6" : paused ? "p5" : "p1"}
            mood={settings ? "normal" : paused ? "sleepy" : "greet"}
          />
          {paused && !settings && (
            <>
              <span className="zzz" style={{ left: 150, top: 30, fontSize: 26 }}>z</span>
              <span className="zzz" style={{ left: 168, top: 12, fontSize: 18 }}>z</span>
            </>
          )}
          <div className="hi">
            <span className="lbl">
              Second Memory · <span className={paused ? "dotst off" : "dotst"} />
              {status}
            </span>
            <b>{title}</b>
            <span>{sub}</span>
          </div>
          <span className="r">
            {settings ? (
              <button className="ib" aria-label="Back" onClick={() => setScreen("panel")}>
                <IconBack />
              </button>
            ) : (
              <button className="ib" aria-label="Menu" onClick={() => setHeaderMenu((v) => !v)}>
                <IconDots />
              </button>
            )}
            <button className="ib" aria-label="Close" onClick={() => invoke("ui_close_panel")}>
              <IconX />
            </button>
          </span>
          {headerMenu && (
            <div className="menu ui header-menu">
              <button className="mi" onClick={() => { setScreen("settings"); setHeaderMenu(false); }}>
                <IconGear /> Settings
              </button>
              <button
                className="mi"
                onClick={() => {
                  void invoke("set_paused", { paused: w.capturing }).then(refresh);
                  setHeaderMenu(false);
                }}
              >
                {w.capturing ? <IconPause size={16} /> : <IconPlay size={16} />}
                {w.capturing ? "Pause capture" : "Resume capture"}
              </button>
            </div>
          )}
        </div>
        <div className="pbody">
          <div className="tear" />
          {(error || w.last_error) && (
            <div className="err" role="alert">
              {error || w.last_error}
              <button className="quiet" onClick={onDismissError}>Dismiss</button>
            </div>
          )}
          {settings ? (
            <SettingsView w={w} intelligence={intelligence} refresh={refresh} setError={setError} />
          ) : (
            <>
              {paused && (
                <div className="paused-note">
                  <div className="t">
                    <b>Second Memory is <em>paused</em></b>
                    <span>Your saved memories are still here. Resume whenever you like.</span>
                  </div>
                  <button className="bpill blue" onClick={() => invoke("set_paused", { paused: false }).then(refresh)}>
                    <IconPlay /> Resume
                  </button>
                </div>
              )}
              {!paused && tab === "home" && card && (
                <SuggestionBody card={card} refresh={refresh} setError={setError} />
              )}
              {!paused && tab !== "home" && card && <CompactStrip card={card} />}
              <div className="tabs">
                {tabBtn("local", "Local memories")}
                {tabBtn("snapshots", "Snapshots")}
                {tabBtn("reminders", "Reminders", counts.reminders || undefined)}
                {tabBtn("cloud", "Cloud", counts.cloud || undefined)}
              </div>
              {(tab === "home" || tab === "local") && (
                tab === "local" ? (
                  <div className="sheet">
                    <div className="note">
                      Grouped from your recent work and everyday activity on this device. Dismiss hides a
                      suggestion for a day.
                    </div>
                    {memories.length === 0 && (
                      <div className="empty">
                        <img src={nimbus.p6} alt="" />
                        <b>No memories <em>yet</em></b>
                        <span>Projects, decisions, preferences and plans will appear here as you work.</span>
                      </div>
                    )}
                    {memories.map((memory) => (
                      <MemoryCard key={memory.id} memory={memory} onFeedback={(forget) => feedback(memory.id, forget)} />
                    ))}
                  </div>
                ) : (
                  <div className="mems">
                    {memories.slice(0, 4).map((memory) => (
                      <div className="mem" key={memory.id}>
                        <div className="mt">
                          <b>{memory.name}</b>
                          <span>{oneLine(memory.sources[0]?.detail || memory.insight || "", 80)}</span>
                          <em>{kindLabel(memory.kind, memory.observations)}</em>
                        </div>
                        <button className="ib dots" aria-label="Open" onClick={() => setTab("local")}>
                          <IconDots />
                        </button>
                      </div>
                    ))}
                    {memories.length === 0 && <div className="note">Nothing saved locally yet.</div>}
                  </div>
                )
              )}
              {tab === "snapshots" && (
                <div className="sheet">
                  <div className="note">What I saw on your screen, saved as you worked.</div>
                  {snapshotError && <div className="warn"><p>Unable to read stored snapshots. Retrying automatically.</p></div>}
                  {!snapshotError && snapshots.length === 0 && (
                    <div className="empty">
                      <img src={nimbus.p6} alt="" />
                      <b>No snapshots <em>yet</em></b>
                      <span>Captured activity will appear here after it is saved.</span>
                    </div>
                  )}
                  {snapshots.map((s) => (
                    <div className="snap" key={s.id}>
                      <div className="h">
                        <span className="app"><i />{s.app || "Unknown app"}</span>
                        <span className="when">{formatWhen(s.started_at)}</span>
                      </div>
                      {s.window_title ? <h3>{s.window_title}</h3> : null}
                      {s.domain || s.url ? <div className="dom">{s.domain || s.url}</div> : null}
                      {s.summary || s.excerpt ? (
                        <p className="d">{s.summary || s.excerpt}</p>
                      ) : (
                        <p className="d muted">No text description captured.</p>
                      )}
                      <div className="meta">
                        {s.chars} char{s.chars === 1 ? "" : "s"} captured
                        {" · "}
                        {s.ingested ? "uploaded to Supermemory" : "stored locally"}
                        {!s.summary && " · no AI summary"}
                      </div>
                    </div>
                  ))}
                </div>
              )}
              {tab === "reminders" && (
                w.reminders.length === 0 ? (
                  <div className="sheet">
                    <div className="empty">
                      <img src={nimbus.p6} alt="" />
                      <b>No reminders <em>yet</em></b>
                      <span>Reminders you save will show up here.</span>
                    </div>
                  </div>
                ) : (
                  <div className="sheet bare">
                    <div className="note" style={{ paddingLeft: 4 }}>Reminders I saved for you.</div>
                    {w.reminders.map((r) => (
                      <div className="rem" key={r.id}>
                        <span className="ic"><IconBell /></span>
                        <div className="t">
                          <b>{r.text}</b>
                          <span>{formatWhen(r.when_iso)}</span>
                        </div>
                        <button className="obtn" onClick={() => invoke("undo_reminder", { id: r.id }).then(refresh)}>
                          Undo
                        </button>
                      </div>
                    ))}
                  </div>
                )
              )}
              {tab === "cloud" && (
                <div className="sheet bare">
                  <div className="note" style={{ paddingLeft: 4 }}>
                    Suggested cloud memories. Approve one to add it to your Supermemory graph.
                  </div>
                  {w.pending_contracts.length === 0 && (
                    <div className="empty">
                      <img src={nimbus.p6} alt="" />
                      <b>Nothing to approve <em>yet</em></b>
                      <span>Suggested memories will show up here for your graph.</span>
                    </div>
                  )}
                  {w.pending_contracts.map((c: Candidate, i: number) => (
                    <div className="cloudc" key={`${c.content}-${i}`}>
                      <span className="lbl"><IconCloud /> Suggested for your graph</span>
                      <p>{c.content}</p>
                      <div className="rowb">
                        <button
                          className="bpill sm blue"
                          onClick={() =>
                            invoke("approve_memory", {
                              content: c.content,
                              kind: c.kind,
                              confidence: c.confidence,
                              triggers: c.triggers,
                            }).then(refresh)
                          }
                        >
                          <IconCheck /> Approve into graph
                        </button>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
