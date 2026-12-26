import { FormEvent, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { nimbus } from "../nimbus";
import { IconArr, IconChevR, IconX } from "../icons";
import type { Widget } from "../types";

export function Welcome({
  w,
  refresh,
  error,
  onDismissError,
}: {
  w: Widget;
  refresh: () => Promise<void>;
  error: string;
  onDismissError: () => void;
}) {
  const [zen, setZen] = useState("");
  const [gemini, setGemini] = useState("");
  const [sm, setSm] = useState("");
  const [openrouter, setOpenrouter] = useState("");
  const [keysOpen, setKeysOpen] = useState(false);
  const [notice, setNotice] = useState("");

  const saveKeys = async () => {
    if (!zen.trim() && !sm.trim() && !gemini.trim() && !openrouter.trim()) return;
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
  };

  const start = async () => {
    await saveKeys();
    await invoke("consent");
    await invoke("ui_after_consent");
    await refresh();
  };

  const onKeys = async (event: FormEvent) => {
    event.preventDefault();
    await saveKeys();
    await refresh();
  };

  return (
    <div className="welcome-root">
      <div className="wel ui grid-bg">
        <button className="px" aria-label="Close" onClick={() => invoke("ui_close_welcome")}>
          <IconX size={13} />
        </button>
        <div className="art">
          <img src={nimbus.p2} alt="" />
        </div>
        <div>
          <span className="lbl">Welcome to Second Memory</span>
          <h1>
            Hi, I'm <em>Nimbus</em>.
            <br />
            I remember things for you.
          </h1>
          <p>
            After you consent, Nimbus captures visible text from permitted foreground Windows apps
            and browser pages, using local OCR when needed. No browser extension is required.
            Unidentified, private, protected and excluded pages are skipped before their content is
            retained or sent anywhere.
          </p>
          <p>
            Original observations stay on this device. With providers configured, cleaned text goes
            to your chosen model and only structured memories go to Supermemory. Offline activity is
            queued locally while processing and reminders pause. Tasks come only from requests and
            commitments in visible email and messages; Nimbus never connects to your accounts.
          </p>
          <div className="warn">
            <p>
              The app skips input controls, but passwords or OTPs visible as pixels can still appear
              in OCR. Review the denylist and your provider's data policy. Paid models can incur
              charges, and free endpoints may train on submitted text.
            </p>
          </div>
          {(error || w.last_error) && (
            <div className="err" role="alert">
              {error || w.last_error}
              <button className="quiet" onClick={onDismissError}>
                Dismiss
              </button>
            </div>
          )}
          <div className="ft">
            <button className="bpill" onClick={() => void start()}>
              I understand — start capturing <IconArr />
            </button>
            <button className="lnk" onClick={() => setKeysOpen((v) => !v)}>
              Add API keys (optional) <IconChevR />
            </button>
          </div>
          {keysOpen && (
            <form className="keys sec" onSubmit={onKeys} onChange={() => setNotice("")}>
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
              <div className="rowb">
                <button className="obtn" disabled={!zen.trim() && !sm.trim() && !gemini.trim() && !openrouter.trim()}>
                  Save keys
                </button>
                <span className="muted" role="status">{notice}</span>
              </div>
            </form>
          )}
        </div>
      </div>
    </div>
  );
}
