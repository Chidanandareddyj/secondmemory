import { useCallback, useEffect, useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { nimbus } from "../nimbus";
import { NimbusLive } from "./NimbusLive";
import { TasksView } from "./TasksView";
import {
  IconBack,
  IconBell,
  IconCheck,
  IconChevR,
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
  type CustomModelConfig,
  type LocalMemory,
  type MemorySource,
  type OpenRouterModel,
  type StoredSnapshot,
  type SuggestionCard,
  type Widget,
} from "../types";

type Tab = "home" | "tasks" | "archive";
type Screen = "panel" | "settings";

async function copyCard(card: SuggestionCard) {
  if (card.copyValue) {
    const value = await invoke<string>("copy_value", { value: card.copyValue });
    await navigator.clipboard.writeText(value);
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
      ? history.find((source) => source.overview)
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
          <p><b>Next step</b>: {next.detail.replace(/^next step\s*[:.]?\s*/i, "")}</p>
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
          <button className={open ? "earlier open" : "earlier"} onClick={() => setOpen((value) => !value)}>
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
        <button className="quiet" onClick={() => setConfirm((value) => !value)}>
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
  setError: (error: string) => void;
}) {
  const [copied, setCopied] = useState(false);
  const [overflow, setOverflow] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [confirmHide, setConfirmHide] = useState(false);
  const dismiss = async () => {
    await invoke("feedback", { kind: "not_now", memoryId: card.memoryId });
    await refresh();
  };

  return (
    <div className="sug">
      <div className="top">
        <span className="lbl">{card.taskId ? "Task reminder" : "Current suggestion"}</span>
        <button className="dis" onClick={() => void dismiss()}>Dismiss</button>
      </div>
      <h2>{card.title}</h2>
      <div className="one">{card.subtitle}</div>
      <div className="say">I found something that might help</div>
      {card.whyNow && <div className="kv"><div><b>Why now</b> · {card.whyNow}</div></div>}
      {card.sourceLine && <div className="src">{card.sourceLine}</div>}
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
        <button
          className="obtn"
          onClick={() => invoke("feedback", { kind: "useful", memoryId: card.memoryId }).then(refresh)}
        >
          Useful
        </button>
        <button
          className="obtn"
          onClick={() => invoke("feedback", { kind: "wrong", memoryId: card.memoryId }).then(refresh)}
        >
          Less like this
        </button>
        <button className="ib dots" aria-label="More" onClick={() => setOverflow((value) => !value)}>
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
          <button
            className="mi"
            onClick={() => invoke("feedback", { kind: "stale", memoryId: card.memoryId }).then(refresh)}
          >
            Outdated
          </button>
          <button
            className="mi"
            onClick={() => { setOverflow(false); setConfirmHide(true); }}
          >
            Hide on device
          </button>
          {card.sourceId?.startsWith("memory:") && card.sourceLabel && (
            <button
              className="mi"
              onClick={() => {
                setOverflow(false);
                setConfirmDelete(true);
              }}
            >
              Delete cloud document
            </button>
          )}
          <button className="mi" onClick={() => setOverflow(false)}>Close</button>
        </div>
      )}
      {confirmHide && (
        <div className="warn">
          <p>Hide this suggestion on this device? The original cloud document will stay in Supermemory.</p>
          <div className="rowb">
            <button className="bpill sm" onClick={() => {
              setConfirmHide(false);
              void invoke("feedback", { kind: "forget", memoryId: card.memoryId })
                .then(refresh).catch((error) => setError(String(error)));
            }}>Confirm hide</button>
            <button className="quiet" onClick={() => setConfirmHide(false)}>Cancel</button>
          </div>
        </div>
      )}
      {confirmDelete && (
        <div className="warn">
          <p>
            Permanently delete this cloud document and its derived knowledge from Supermemory?
            Local snapshots and separate archived documents stay.
          </p>
          <div className="rowb">
            <button
              className="bpill sm"
              onClick={async () => {
                try {
                  await invoke("remove_graph_source", {
                    memoryId: card.memoryId,
                    sourceId: card.sourceId,
                  });
                  setConfirmDelete(false);
                  await refresh();
                } catch (error) {
                  setError(String(error));
                }
              }}
            >
              Delete cloud document
            </button>
            <button className="quiet" onClick={() => setConfirmDelete(false)}>Cancel</button>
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
        <span className="lbl">{card.taskId ? "Task reminder" : "Current suggestion"}</span>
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
  refresh,
  setError,
}: {
  w: Widget;
  refresh: () => Promise<void>;
  setError: (error: string) => void;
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
  const [customUrl, setCustomUrl] = useState("");
  const [customSavedUrl, setCustomSavedUrl] = useState("");
  const [customModel, setCustomModel] = useState("");
  const [customKey, setCustomKey] = useState("");
  const [customHasKey, setCustomHasKey] = useState(false);
  const [customNotice, setCustomNotice] = useState("");
  const [customBusy, setCustomBusy] = useState("");
  const [confirmSwitch, setConfirmSwitch] = useState(false);
  const [cloud, setCloud] = useState<[boolean, boolean] | null>(null);
  const [confirmEnable, setConfirmEnable] = useState(false);
  const [cloudBusy, setCloudBusy] = useState(false);
  const offline = w.offline === true;

  useEffect(() => {
    invoke<[boolean, boolean]>("cloud_memory_settings")
      .then(setCloud).catch((error) => setError(String(error)));
    invoke<AppConfig>("config")
      .then((config) => {
        setModels((config.openrouter_models || []).map((model) => ({
          id: model.id,
          name: model.id,
          supports_images: model.supports_images,
        })));
        setSelectedModel(config.selected_openrouter_model || "");
      })
      .catch((error) => setError(String(error)));
    invoke<CustomModelConfig>("custom_model_get")
      .then((config) => {
        setCustomUrl(config.url);
        setCustomSavedUrl(config.url);
        setCustomModel(config.model);
        setCustomHasKey(config.hasKey);
      })
      .catch((error) => setError(String(error)));
  }, [setError]);

  const saveKeys = async (event: FormEvent) => {
    event.preventDefault();
    try {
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
      setCloud(await invoke<[boolean, boolean]>("cloud_memory_settings"));
      await refresh();
    } catch (error) {
      setError(String(error));
    }
  };

  const changeCloud = async (enabled: boolean) => {
    setCloudBusy(true);
    try {
      await invoke("set_graph_enabled", { enabled });
      setConfirmEnable(false);
      setCloud(await invoke<[boolean, boolean]>("cloud_memory_settings"));
      await refresh();
    } catch (error) {
      setError(String(error));
    } finally {
      setCloudBusy(false);
    }
  };

  const switchProviders = async () => {
    setCustomBusy("switch");
    try {
      await invoke("use_standard_providers", { confirmed: true });
      setConfirmSwitch(false);
      setCustomHasKey(false);
      setCustomSavedUrl("");
      setCustomUrl("");
      setCustomModel("");
      setCustomKey("");
      setCustomNotice("Switched to standard providers.");
      await refresh();
    } catch (error) {
      setError(String(error));
    } finally {
      setCustomBusy("");
    }
  };

  const customArgs = () => ({
    url: customUrl.trim(),
    model: customModel.trim(),
    apiKey: customKey.trim(),
  });

  const saveCustomModel = async (event: FormEvent) => {
    event.preventDefault();
    setCustomBusy("save");
    setCustomNotice("");
    try {
      await invoke("custom_model_save", customArgs());
      const saved = await invoke<CustomModelConfig>("custom_model_get");
      setCustomUrl(saved.url);
      setCustomSavedUrl(saved.url);
      setCustomModel(saved.model);
      setCustomHasKey(saved.hasKey);
      setCustomKey("");
      setCustomNotice("Custom model saved.");
      setConfirmSwitch(false);
      await refresh();
    } catch (error) {
      setError(String(error));
    } finally {
      setCustomBusy("");
    }
  };

  const testCustomModel = async () => {
    setCustomBusy("test");
    setCustomNotice("");
    try {
      const result = await invoke<unknown>("custom_model_test", customArgs());
      setCustomNotice(typeof result === "string" && result ? result : "Connection successful.");
    } catch (error) {
      setError(String(error));
    } finally {
      setCustomBusy("");
    }
  };

  const chosenModel = models.find((model) => model.id === selectedModel);
  const filterQuery = modelFilter.trim().toLowerCase();
  const visibleModels = filterQuery
    ? models.filter((model) =>
        model.id.toLowerCase().includes(filterQuery) || model.name.toLowerCase().includes(filterQuery))
    : models;
  const pickerModels = selectedModel && !visibleModels.some((model) => model.id === selectedModel)
    ? [{
        id: selectedModel,
        name: chosenModel?.name ?? selectedModel,
        supports_images: chosenModel?.supports_images ?? false,
      }, ...visibleModels]
    : visibleModels;

  const chooseModel = async (id: string) => {
    if (!id) return;
    const chosen = models.find((model) => model.id === id);
    try {
      await invoke("set_openrouter_model", { modelId: id, supportsImages: !!chosen?.supports_images });
      setSelectedModel(id);
      setModelNotice("Saved. Applies to the next AI request.");
      await refresh();
    } catch (error) {
      setError(String(error));
    }
  };

  let customOriginChanged = false;
  if (customHasKey) {
    try {
      customOriginChanged = new URL(customSavedUrl).origin !== new URL(customUrl.trim()).origin;
    } catch {
      customOriginChanged = true;
    }
  }
  const customReady = !!customUrl.trim() && !!customModel.trim()
    && (!!customKey.trim() || (customHasKey && !customOriginChanged));

  return (
    <>
      <div className="setrow">
        <div className="t">
          <b>Capture</b>
          <span>
            <span className={w.capturing && !offline ? "dotst" : "dotst off"} />
            {!w.capturing
              ? "Paused — nothing is being saved"
              : offline
                ? "Offline — saving permitted activity locally"
                : "Capturing permitted visible text"}
          </span>
        </div>
        <button
          className="obtn"
          onClick={() => invoke("set_paused", { paused: w.capturing }).then(refresh)}
        >
          {w.capturing ? <><IconPause /> Pause capture</> : <><IconPlay /> Resume</>}
        </button>
      </div>

      <section className="sec">
        <h4>
          Privacy &amp; processing
          <span className="r">{!w.capturing ? "Paused" : offline ? "Offline" : "Local filtering on"}</span>
        </h4>
        <div className="sub">
          {w.privacy_note ||
            "Unidentified, private, protected and excluded pages are skipped. Original observations stay on this device. Only cleaned batches go to your configured model, and only structured memories go to Supermemory."}
        </div>
        <div className="sub">
          {offline
            ? "New activity is queued locally. Cloud processing and reminders resume after services return; no local ranking fallback is used."
            : w.pipeline_note || "Only activity captured after the new pipeline started can enter processing, search or reminders."}
        </div>
      </section>

      <form className="sec" onSubmit={saveKeys} onChange={() => setNotice("")}>
        <h4>API keys<span className="r">Saved with Windows DPAPI</span></h4>
        <div className="sub">Leave a field blank to keep its current key.</div>
        <div className="fgrid">
          <div className="fld">
            <label>OpenCode Zen</label>
            <input type="password" autoComplete="off" value={zen} onChange={(event) => setZen(event.target.value)} />
          </div>
          <div className="fld">
            <label>Supermemory</label>
            <input type="password" autoComplete="off" value={sm} onChange={(event) => setSm(event.target.value)} />
          </div>
          <div className="fld">
            <label>OpenRouter (optional)</label>
            <input type="password" autoComplete="off" value={openrouter} onChange={(event) => setOpenrouter(event.target.value)} />
          </div>
          <div className="fld">
            <label>Gemini (optional)</label>
            <input type="password" autoComplete="off" value={gemini} onChange={(event) => setGemini(event.target.value)} />
          </div>
        </div>
        <div className="sub" style={{ marginTop: 8 }}>
          Your model receives cleaned text for processing. Supermemory receives structured memories
          and processed search descriptions, never raw capture fallbacks. Service limits and charges may apply.
        </div>
        <div className="rowb">
          <button className="obtn" disabled={!zen.trim() && !sm.trim() && !gemini.trim() && !openrouter.trim()}>
            Save keys
          </button>
          <span className="muted" role="status">{notice}</span>
        </div>
      </form>

      <form
        className="sec"
        onSubmit={saveCustomModel}
        onChange={() => {
          setCustomNotice("");
        }}
      >
        <h4>
          OpenAI-compatible model
          <span className="r">{customHasKey ? "Key saved" : "No key saved"}</span>
        </h4>
        <div className="sub">
          Use one full chat completions URL and model ID for memory extraction and recall. The URL is
          used exactly as entered; no endpoint path is appended. HTTPS is required except for loopback
          local endpoints.
        </div>
        <label className="settings-field">
          Chat completions URL
          <input
            type="url"
            className="inp-full"
            required
            spellCheck={false}
            placeholder="https://example.com/v1/chat/completions"
            value={customUrl}
            onChange={(event) => setCustomUrl(event.target.value)}
          />
        </label>
        <label className="settings-field">
          Model ID
          <input
            className="inp-full"
            required
            spellCheck={false}
            placeholder="your-model-id"
            value={customModel}
            onChange={(event) => setCustomModel(event.target.value)}
          />
        </label>
        <label className="settings-field">
          API key {customHasKey && !customOriginChanged && <span>(leave empty to reuse the saved key on this origin)</span>}
          {customOriginChanged && <span>(a new key is required for this provider origin)</span>}
          <input
            type="password"
            className="inp-full"
            autoComplete="off"
            required={!customHasKey || customOriginChanged}
            value={customKey}
            onChange={(event) => setCustomKey(event.target.value)}
          />
        </label>
        {customOriginChanged && !customKey.trim() && (
          <div className="sub">The provider origin changed. Enter a new API key; the saved key will not be reused.</div>
        )}
        <div className="rowb">
          <button className="bpill sm blue" disabled={!!customBusy || !customReady}>
            {customBusy === "save" ? "Saving…" : "Save custom model"}
          </button>
          <button
            className="obtn"
            type="button"
            disabled={!!customBusy || !customReady}
            onClick={() => void testCustomModel()}
          >
            {customBusy === "test" ? "Testing…" : "Test with synthetic text"}
          </button>
        </div>
        <div className="sub">Testing sends synthetic text only, not your captured activity. Redirects are not followed.</div>
        {customSavedUrl && (
          <div className="sub">
            Only your custom model receives new model requests. If unavailable, processing waits.
            {confirmSwitch ? (
              <div className="warn">
                <p>Stop using this custom model? OpenRouter, Zen and Gemini may receive queued and new cleaned activity using your saved keys. Without a configured provider, processing waits. The custom key stays saved on this device.</p>
                <div className="rowb">
                  <button type="button" className="bpill sm" disabled={!!customBusy} onClick={() => void switchProviders()}>Confirm switch</button>
                  <button type="button" className="quiet" disabled={!!customBusy} onClick={() => setConfirmSwitch(false)}>Cancel</button>
                </div>
              </div>
            ) : (
              <button type="button" className="obtn" disabled={!!customBusy} onClick={() => setConfirmSwitch(true)}>Switch to standard providers</button>
            )}
          </div>
        )}
        <span className="muted" role="status">{customNotice}</span>
      </form>

      <section className="sec">
        <h4>OpenRouter model<span className="r">{models.length ? `${models.length} loaded` : "No models loaded"}</span></h4>
        <div className="sub">Existing provider settings remain available. Charges may apply.</div>
        <div className="rowb">
          <input
            className="inp-full"
            style={{ flex: "0 0 130px", color: "#a39a8a" }}
            value={modelFilter}
            onChange={(event) => setModelFilter(event.target.value)}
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
              } catch (error) {
                setError(String(error));
              } finally {
                setLoadingModels(false);
              }
            }}
          >
            {loadingModels ? "Loading…" : "Load models"}
          </button>
        </div>
        <div className="rowb" style={{ marginTop: 8 }}>
          <select
            className="inp-full"
            value={selectedModel}
            aria-label="OpenRouter model"
            onChange={(event) => void chooseModel(event.target.value)}
          >
            {!selectedModel ? <option value="">{models.length ? "Choose a model" : "No models loaded"}</option> : null}
            {pickerModels.map((model) => (
              <option key={model.id} value={model.id}>{modelLabel(model)}</option>
            ))}
          </select>
        </div>
        <div className="sub" style={{ marginTop: 8 }}>
          {chosenModel?.context_length
            ? `Selected context ${chosenModel.context_length} tokens`
            : "Saving an OpenRouter key enables its default model unless you select another."}
        </div>
        <span className="muted" role="status">{modelNotice}</span>
      </section>

      <section className="sec">
        <h4>Optional denylist</h4>
        <div className="sub">Excluded apps and domains are skipped before text is retained or sent anywhere.</div>
        <div className="rowb" style={{ marginTop: 8 }}>
          <input
            className="inp-full"
            value={deny}
            onChange={(event) => setDeny(event.target.value)}
            placeholder="app or domain"
            aria-label="App or domain to exclude"
          />
          <button
            className="obtn"
            onClick={() => invoke("add_denylist", { entry: deny }).then(() => {
              setDeny("");
              return refresh();
            })}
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

      <section className="sec">
        <h4>Cloud memory<span className="r">{!cloud ? "Checking…" : !cloud[0] ? "Off" : !cloud[1] ? "Needs Supermemory key" : offline ? "Waiting for connection" : "Enabled"}</span></h4>
        <div className="sub">
          Supermemory stores and searches structured memories in the current collection. Existing
          local and cloud history is preserved and is not backfilled.
        </div>
        <div className="sub">Turning off Supermemory pauses uploads, searches and reminders. Your model can still process cleaned text. Pause capture to stop all processing.</div>
        {cloud && (
          <div className="rowb">
            {cloud[0] ? (
              <button className="obtn" disabled={cloudBusy} onClick={() => void changeCloud(false)}>Turn off Supermemory</button>
            ) : confirmEnable ? (
              <div className="warn">
                <p>Send queued and new structured memories and search descriptions to Supermemory and resume reminders?</p>
                <button className="bpill sm" disabled={cloudBusy} onClick={() => void changeCloud(true)}>Confirm enable</button>
                <button className="quiet" disabled={cloudBusy} onClick={() => setConfirmEnable(false)}>Cancel</button>
              </div>
            ) : (
              <button className="obtn" disabled={cloudBusy} onClick={() => setConfirmEnable(true)}>Enable Supermemory</button>
            )}
          </div>
        )}
        <div className="bar"><div className="fill" style={{ width: Math.min(100, w.sm_usage_ratio * 100) + "%" }} /></div>
        <div className="sub">Estimated Supermemory budget used · {Math.round(w.sm_usage_ratio * 100)}%</div>
        <div className="sub">{w.quota_note || `${w.retrieved_count} structured memory matches`}</div>
      </section>

      <section className="sec">
        <h4>This device</h4>
        <p style={{ marginTop: 8 }}>
          <strong>{w.now_app || "—"}</strong>{w.now_title ? ` · ${w.now_title}` : ""}
        </p>
        <div className="sub">{w.capture_note || "No capture yet"}</div>
        <div className="sub">
          {w.episodes_stored} stored episode{w.episodes_stored === 1 ? "" : "s"}
          {w.last_capture_at ? ` · last activity ${formatWhen(w.last_capture_at)}` : ""}
        </div>
      </section>
    </>
  );
}

export function Panel({
  w,
  refresh,
  error,
  onDismissError,
  setError,
}: {
  w: Widget;
  refresh: () => Promise<void>;
  error: string;
  onDismissError: () => void;
  setError: (error: string) => void;
}) {
  const [screen, setScreen] = useState<Screen>(() =>
    (window as Window & { __NIMBUS_OPEN?: string }).__NIMBUS_OPEN === "settings" ? "settings" : "panel");
  const [tab, setTabState] = useState<Tab>(() => {
    try {
      const saved = localStorage.getItem("nimbus.panel.tab");
      return saved === "tasks" || saved === "archive" ? saved : "home";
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
    const unlisten = listen<string>("nimbus-open", (event) => {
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
      void unlisten.then((stop) => stop());
    };
  }, []);

  const loadLibrary = useCallback(async () => {
    setMemories(await invoke<LocalMemory[]>("local_memories"));
  }, []);

  useEffect(() => {
    if (screen !== "panel") return;
    void loadLibrary();
    const timer = setInterval(() => {
      if (!document.hidden) void loadLibrary();
    }, 15_000);
    return () => clearInterval(timer);
  }, [screen, loadLibrary]);

  useEffect(() => {
    if (tab !== "archive") return;
    let live = true;
    const load = async () => {
      const list = await invoke<StoredSnapshot[]>("list_snapshots", { limit: 50 }).catch(() => null);
      if (!live) return;
      setSnapshotError(!list);
      setSnapshots(list || []);
    };
    void load();
    const timer = setInterval(() => {
      if (!document.hidden) void load();
    }, 10_000);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [tab]);

  const card = cardFromWidget(w);
  const paused = !w.capturing;
  const offline = w.offline === true;
  const settings = screen === "settings";
  const title = settings
    ? <>Your <em>settings</em></>
    : paused
      ? <>Shh, I'm <em>napping</em></>
      : <>Hi, I'm <em>Nimbus</em></>;
  const sub = settings
    ? "Capture, privacy, models and denylist"
    : paused
      ? "Nothing is being saved right now"
      : offline
        ? "Saving permitted activity on this device"
        : "I remember things for you";
  const status = paused ? "Paused" : offline ? "Offline" : "Capturing";

  const feedback = async (id: string, forget: boolean) => {
    await invoke("recall_feedback", { id, forget });
    await loadLibrary();
    await refresh();
  };

  const tabButton = (id: Tab, label: string) => (
    <button className={tab === id ? "on" : ""} onClick={() => setTab(id)}>{label}</button>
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
              Second Memory · <span className={paused || offline ? "dotst off" : "dotst"} />{status}
            </span>
            <b>{title}</b>
            <span>{sub}</span>
          </div>
          <span className="r">
            {settings ? (
              <button className="ib" aria-label="Back" onClick={() => setScreen("panel")}><IconBack /></button>
            ) : (
              <button className="ib" aria-label="Menu" onClick={() => setHeaderMenu((value) => !value)}><IconDots /></button>
            )}
            <button className="ib" aria-label="Close" onClick={() => invoke("ui_close_panel")}><IconX /></button>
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
            <SettingsView w={w} refresh={refresh} setError={setError} />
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
              {!paused && offline && (
                <div className="paused-note offline-note" role="status">
                  <div className="t">
                    <b>You're <em>offline</em></b>
                    <span>Permitted activity is being saved locally. Processing and reminders will resume when services return.</span>
                  </div>
                </div>
              )}
              {!paused && !offline && tab === "home" && card && (
                <SuggestionBody key={card.id} card={card} refresh={refresh} setError={setError} />
              )}
              {!paused && !offline && tab !== "home" && card && <CompactStrip card={card} />}
              <div className="tabs">
                {tabButton("home", "Memories")}
                {tabButton("tasks", "Tasks")}
                {tabButton("archive", "Archive")}
              </div>
              {tab === "home" && (
                <div className="mems">
                  <div className="note">Recent memories on this device. Captured activity stays in Archive for 90 days.</div>
                  {memories.slice(0, 4).map((memory) => (
                    <div className="mem" key={memory.id}>
                      <div className="mt">
                        <b>{memory.name}</b>
                        <span>{oneLine(memory.sources[0]?.detail || memory.insight || "", 80)}</span>
                        <em>{kindLabel(memory.kind, memory.observations)}</em>
                      </div>
                      <button className="ib dots" aria-label={`Open ${memory.name}`} onClick={() => setTab("archive")}>
                        <IconDots />
                      </button>
                    </div>
                  ))}
                  {memories.length === 0 && (
                    <div className="empty">
                      <img src={nimbus.p6} alt="" />
                      <b>No memories <em>yet</em></b>
                      <span>Decisions, preferences and unfinished work will appear here as you work.</span>
                    </div>
                  )}
                </div>
              )}
              {tab === "tasks" && <TasksView refresh={refresh} setError={setError} />}
              {tab === "archive" && (
                <div className="sheet archive-view">
                  <div className="note">
                    Your on-device history remains readable here. Historical entries are not uploaded
                    into the new memory collection.
                  </div>
                  <h3 className="archive-title">Memory history</h3>
                  {memories.length === 0 && <div className="note">No saved memory groups yet.</div>}
                  {memories.map((memory) => (
                    <MemoryCard key={memory.id} memory={memory} onFeedback={(forget) => feedback(memory.id, forget)} />
                  ))}
                  <div className="archive-divider" />
                  <h3 className="archive-title">Snapshot history</h3>
                  {snapshotError && <div className="warn"><p>Unable to read stored snapshots. Retrying automatically.</p></div>}
                  {!snapshotError && snapshots.length === 0 && <div className="note">No snapshots saved yet.</div>}
                  {snapshots.map((snapshot) => (
                    <div className="snap" key={snapshot.id}>
                      <div className="h">
                        <span className="app"><i />{snapshot.app || "Unknown app"}</span>
                        <span className="when">{formatWhen(snapshot.started_at)}</span>
                      </div>
                      {snapshot.window_title && <h3>{snapshot.window_title}</h3>}
                      {(snapshot.domain || snapshot.url) && <div className="dom">{snapshot.domain || snapshot.url}</div>}
                      {snapshot.summary || snapshot.excerpt
                        ? <p className="d">{snapshot.summary || snapshot.excerpt}</p>
                        : <p className="d muted">No text description captured.</p>}
                      <div className="meta">
                        {snapshot.chars} char{snapshot.chars === 1 ? "" : "s"} captured
                        {" · "}{snapshot.ingested ? "processed by Supermemory" : "stored locally"}
                      </div>
                    </div>
                  ))}
                  {w.reminders.length > 0 && (
                    <>
                      <div className="archive-divider" />
                      <h3 className="archive-title">Earlier reminders</h3>
                      {w.reminders.map((reminder) => (
                        <div className="rem" key={reminder.id}>
                          <span className="ic"><IconBell /></span>
                          <div className="t">
                            <b>{reminder.text}</b>
                            <span>{formatWhen(reminder.when_iso)}</span>
                          </div>
                          <button className="obtn" onClick={() => invoke("undo_reminder", { id: reminder.id }).then(refresh)}>
                            Undo
                          </button>
                        </div>
                      ))}
                    </>
                  )}
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
