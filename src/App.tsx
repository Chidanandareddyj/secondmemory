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

type Widget = {
  capturing: boolean;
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
};

export default function App() {
  const [w, setW] = useState<Widget | null>(null);
  const [deny, setDeny] = useState("");
  const [zen, setZen] = useState("");
  const [gemini, setGemini] = useState("");
  const [sm, setSm] = useState("");
  const [copied, setCopied] = useState("");

  const refresh = useCallback(async () => {
    const next = await invoke<Widget>("widget_state");
    setW(next);
  }, []);

  useEffect(() => {
    refresh();
    const t = setInterval(refresh, 2500);
    return () => clearInterval(t);
  }, [refresh]);

  if (!w) return <main className="shell">Loading…</main>;

  if (!w.consented) {
    return (
      <main className="shell">
        <h1>Second Memory</h1>
        <p>
          After you consent, this app captures visible text from the foreground window and
          browser pages, OCR on meaningful screenshot changes, then sends text to hosted
          Supermemory and a free LLM.
        </p>
        <p className="warn">
          Keystrokes and typed field values are not collected. Passwords or OTPs that are
          visible as pixels can still appear in OCR. Free LLM endpoints may train on
          submitted screen text. NVIDIA free models are excluded for that reason.
        </p>
        <button
          onClick={async () => {
            await invoke("consent");
            await refresh();
          }}
        >
          I understand — start capturing
        </button>
        <section>
          <h2>Keys (stored with DPAPI)</h2>
          <input placeholder="OpenCode Zen API key" value={zen} onChange={(e) => setZen(e.target.value)} />
          <input placeholder="Supermemory API key" value={sm} onChange={(e) => setSm(e.target.value)} />
          <input placeholder="Gemini key (optional fallback)" value={gemini} onChange={(e) => setGemini(e.target.value)} />
          <button
            onClick={async () => {
              await invoke("save_keys", { zen, gemini, supermemory: sm });
            }}
          >
            Save keys
          </button>
        </section>
      </main>
    );
  }

  return (
    <main className="shell">
      <header>
        <strong>{w.capturing ? "Capturing" : "Paused"}</strong>
        <span className="muted">{w.provider}</span>
        <button onClick={async () => { await invoke("set_paused", { paused: w.capturing }); await refresh(); }}>
          {w.capturing ? "Pause" : "Resume"}
        </button>
      </header>
      <p className="muted">{w.quota_note || "Ready"}</p>
      <section className="card">
        <p>
          <strong>{w.now_app || "—"}</strong>
          {w.now_title ? ` · ${w.now_title}` : ""}
        </p>
        <p className="muted">{w.capture_note || "No capture yet"}</p>
        <p className="muted">
          {w.episodes_stored} stored episode{w.episodes_stored === 1 ? "" : "s"}
          {w.last_capture_at ? ` · last tick ${w.last_capture_at}` : ""}
        </p>
      </section>
      <div className="bar">
        <div className="fill" style={{ width: `${Math.min(100, w.sm_usage_ratio * 100)}%` }} />
      </div>
      <p className="muted">Supermemory free budget {Math.round(w.sm_usage_ratio * 100)}%</p>

      {w.suggestion ? (
        <section className="card">
          <p>{w.suggestion.text}</p>
          <p className="muted">
            {w.suggestion.why_now}
            {w.suggestion.source_date ? ` · source ${w.suggestion.source_date}` : ""}
            {w.suggestion.judged ? "" : " · unjudged"}
          </p>
          <div className="row">
            {w.suggestion.open_url ? (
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
            {["useful", "wrong", "not_now", "stale", "forget"].map((k) => (
              <button key={k} onClick={() => invoke("feedback", { kind: k, memoryId: w.suggestion!.memory_id }).then(refresh)}>
                {k.replace("_", " ")}
              </button>
            ))}
          </div>
          {copied ? <p className="muted">{copied}</p> : null}
        </section>
      ) : (
        <p className="muted">No suggestion. The widget stays quiet until something is useful.</p>
      )}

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

      <section>
        <h2>Durable memories</h2>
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
