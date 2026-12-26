import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { IconBell, IconCheck, IconPlay, IconX } from "../icons";
import { formatWhen, type MemoryTask, type TaskAction } from "../types";
import { nimbus } from "../nimbus";

const closedStatus = (status: string) =>
  ["done", "not_mine", "cancelled", "canceled"].includes(status.toLowerCase());

const statusLabel = (status: string) => {
  if (status === "done") return "Done";
  if (status === "not_mine") return "Not mine";
  if (status === "cancelled" || status === "canceled") return "Cancelled";
  return "Open";
};

const dateTimeInputValue = (iso: string | null) => {
  if (!iso) return "";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  const local = new Date(date.getTime() - date.getTimezoneOffset() * 60_000);
  return local.toISOString().slice(0, 16);
};

const dateTimeInputIso = (value: string) => {
  if (!value) return null;
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) throw new Error("Choose a valid deadline.");
  return date.toISOString();
};

function TaskCard({
  task,
  busy,
  onAction,
}: {
  task: MemoryTask;
  busy: string;
  onAction: (id: string, action: TaskAction, until?: string | null) => Promise<boolean>;
}) {
  const [editing, setEditing] = useState(false);
  const [deadline, setDeadline] = useState(() => dateTimeInputValue(task.dueAt));
  const [editError, setEditError] = useState("");
  const closed = closedStatus(task.status);
  const dueTime = task.dueAt ? new Date(task.dueAt).getTime() : Number.NaN;
  const overdue = !closed && Number.isFinite(dueTime) && dueTime < Date.now();
  const snoozeTime = task.snoozedUntil ? new Date(task.snoozedUntil).getTime() : Number.NaN;
  const snoozed = !closed && Number.isFinite(snoozeTime) && snoozeTime > Date.now();

  const reschedule = async () => {
    setEditError("");
    try {
      const until = dateTimeInputIso(deadline);
      if (await onAction(task.id, "reschedule", until)) setEditing(false);
    } catch (error) {
      setEditError(String(error));
    }
  };

  return (
    <article className={`task${closed ? " closed" : ""}`}>
      <div className="task-head">
        <span className="ic"><IconBell /></span>
        <div className="t">
          <div className="eyebrow">{statusLabel(task.status)}</div>
          <b>{task.text}</b>
        </div>
      </div>
      <div className="task-meta">
        <span className={overdue ? "overdue" : ""}>
          {task.dueAt ? `${overdue ? "Overdue · " : "Due "}${formatWhen(task.dueAt)}` : "No deadline"}
        </span>
        {snoozed && <span>Snoozed until {formatWhen(task.snoozedUntil!)}</span>}
      </div>
      {closed ? (
        <div className="rowb">
          <button
            className="obtn"
            disabled={!!busy}
            onClick={() => void onAction(task.id, "reopen", null)}
          >
            <IconPlay /> {busy === `${task.id}:reopen` ? "Reopening…" : "Reopen"}
          </button>
        </div>
      ) : (
        <>
          <div className="task-actions">
            <button
              className="bpill sm blue"
              disabled={!!busy}
              onClick={() => void onAction(task.id, "done", null)}
            >
              <IconCheck /> {busy === `${task.id}:done` ? "Saving…" : "Done"}
            </button>
            <button
              className="obtn"
              disabled={!!busy}
              title="Snooze for one hour"
              onClick={() =>
                void onAction(
                  task.id,
                  "snooze",
                  new Date(Date.now() + 60 * 60 * 1000).toISOString(),
                )
              }
            >
              {busy === `${task.id}:snooze` ? "Snoozing…" : "Snooze 1 hour"}
            </button>
            <button
              className="obtn"
              disabled={!!busy}
              onClick={() => void onAction(task.id, "not_mine", null)}
            >
              <IconX /> Not mine
            </button>
            <button
              className="quiet"
              disabled={!!busy}
              onClick={() => {
                setDeadline(dateTimeInputValue(task.dueAt));
                setEditing((value) => !value);
              }}
            >
              {editing ? "Cancel" : task.dueAt ? "Correct deadline" : "Add deadline"}
            </button>
          </div>
          {editing && (
            <div className="deadline-editor">
              <label>
                Deadline in your local time
                <input
                  type="datetime-local"
                  value={deadline}
                  aria-label={`Deadline for ${task.text}`}
                  onChange={(event) => setDeadline(event.target.value)}
                />
              </label>
              <div className="rowb">
                <button
                  className="bpill sm"
                  disabled={!!busy || !deadline}
                  onClick={() => void reschedule()}
                >
                  Save deadline
                </button>
              </div>
              {editError && <div className="ptask-error" role="alert">{editError}</div>}
            </div>
          )}
        </>
      )}
    </article>
  );
}

export function TasksView({
  refresh,
  setError,
}: {
  refresh: () => Promise<void>;
  setError: (error: string) => void;
}) {
  const [tasks, setTasks] = useState<MemoryTask[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [loadFailed, setLoadFailed] = useState(false);
  const [showClosed, setShowClosed] = useState(false);
  const [busy, setBusy] = useState("");

  const load = useCallback(async () => {
    try {
      const next = await invoke<MemoryTask[]>("list_tasks");
      setTasks(next);
      setLoadFailed(false);
    } catch {
      setLoadFailed(true);
    } finally {
      setLoaded(true);
    }
  }, []);

  useEffect(() => {
    void load();
    const timer = setInterval(() => {
      if (!document.hidden) void load();
    }, 10_000);
    return () => clearInterval(timer);
  }, [load]);

  const onAction = async (id: string, action: TaskAction, until: string | null = null) => {
    setBusy(`${id}:${action}`);
    try {
      await invoke("task_action", { id, action, until });
      await Promise.all([load(), refresh()]);
      return true;
    } catch (error) {
      setError(String(error));
      return false;
    } finally {
      setBusy("");
    }
  };

  const open = tasks
    .filter((task) => !closedStatus(task.status))
    .sort((a, b) => {
      if (!a.dueAt) return b.dueAt ? 1 : a.text.localeCompare(b.text);
      if (!b.dueAt) return -1;
      return new Date(a.dueAt).getTime() - new Date(b.dueAt).getTime();
    });
  const closed = tasks.filter((task) => closedStatus(task.status));

  return (
    <div className="sheet bare tasks-view">
      <div className="note">
        Requests and commitments found in visible email and messages. Corrections stay on this device
        and are preserved when the same evidence is processed again.
      </div>
      {loadFailed && (
        <div className="warn"><p>Unable to read tasks. Retrying automatically.</p></div>
      )}
      {loaded && !loadFailed && open.length === 0 && (
        <div className="empty">
          <img src={nimbus.p6} alt="" />
          <b>No open tasks <em>yet</em></b>
          <span>Nimbus adds a task only when a visible request or commitment clearly belongs to you.</span>
        </div>
      )}
      {!loadFailed && open.map((task) => (
        <TaskCard key={task.id} task={task} busy={busy} onAction={onAction} />
      ))}
      {closed.length > 0 && (
        <div className="closed-tasks">
          <button className="earlier" onClick={() => setShowClosed((value) => !value)}>
            {showClosed ? "Hide" : "Show"} completed and corrected tasks ({closed.length})
          </button>
          {showClosed && closed.map((task) => (
            <TaskCard key={task.id} task={task} busy={busy} onAction={onAction} />
          ))}
        </div>
      )}
    </div>
  );
}
