import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { NimbusLive } from "./NimbusLive";
import { Barcode, IconCheck, IconCopy, IconX } from "../icons";
import { cardFromWidget, type SuggestionCard, type TaskAction, type Widget } from "../types";

async function copyCard(card: SuggestionCard) {
  if (card.copyValue) {
    const value = await invoke<string>("copy_value", { value: card.copyValue });
    await navigator.clipboard.writeText(value);
  } else {
    await navigator.clipboard.writeText(card.copyText);
  }
}

export function Popup({ w }: { w: Widget }) {
  // An offline transition must not leave a stale warm-window reminder visible.
  const card = w.offline ? null : cardFromWidget(w);
  const [copied, setCopied] = useState(false);
  const [taskBusy, setTaskBusy] = useState<TaskAction | null>(null);
  const [taskError, setTaskError] = useState("");

  useEffect(() => {
    setCopied(false);
    setTaskError("");
    setTaskBusy(null);
  }, [card?.id]);

  if (!card) return <div className="popup-root" />;

  const onCopy = async () => {
    await copyCard(card);
    setCopied(true);
    await invoke("ui_popup_copied");
  };

  const onTaskAction = async (action: TaskAction) => {
    if (!card.taskId || taskBusy) return;
    setTaskBusy(action);
    setTaskError("");
    try {
      const until = action === "snooze"
        ? new Date(Date.now() + 60 * 60 * 1000).toISOString()
        : null;
      await invoke("task_action", { id: card.taskId, action, until });
    } catch (error) {
      setTaskError(String(error));
      setTaskBusy(null);
    }
  };

  return (
    <div className="popup-root">
      <div className="pop ui" id="pop">
        <div className={card.taskId ? "card tk task" : "card tk"}>
          <div className="main">
            <span className="lbl">{card.taskId ? "A task from Nimbus" : "A little note from Nimbus"}</span>
            <div className="ptitle">{card.title}</div>
            <div className="psub">{card.subtitle}</div>
            {card.taskId && (
              <>
                <div className="ptasks" aria-label="Task corrections">
                  <button
                    className="pdone"
                    disabled={!!taskBusy}
                    onClick={() => void onTaskAction("done")}
                  >
                    {taskBusy === "done" ? "Saving…" : "Done"}
                  </button>
                  <button
                    disabled={!!taskBusy}
                    title="Snooze for one hour"
                    onClick={() => void onTaskAction("snooze")}
                  >
                    {taskBusy === "snooze" ? "Saving…" : "Snooze"}
                  </button>
                  <button
                    disabled={!!taskBusy}
                    onClick={() => void onTaskAction("not_mine")}
                  >
                    {taskBusy === "not_mine" ? "Saving…" : "Not mine"}
                  </button>
                </div>
                {taskError && <div className="ptask-error" role="alert">{taskError}</div>}
              </>
            )}
          </div>
          <div className={copied ? "stub done" : "stub"}>
            <button className="px" aria-label="Close" onClick={() => invoke("ui_ignore_popup")}>
              <IconX size={13} />
            </button>
            <button className="cp" onClick={() => void onCopy()} aria-label={copied ? "Copied" : "Copy"}>
              {copied ? <IconCheck size={22} /> : <IconCopy size={19} />}
            </button>
            <span className="cw">{copied ? "Copied" : "Copy"}</span>
            <span className="bc"><Barcode color="#fff" height={12} /></span>
          </div>
        </div>
      </div>
      <NimbusLive className="peek-live" pose="p3" mood={copied ? "happy" : "curious"} />
    </div>
  );
}
