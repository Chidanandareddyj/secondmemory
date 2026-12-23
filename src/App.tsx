import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { viewFromLocation } from "./nimbus";
import type { Intelligence, Widget } from "./types";
import { Panel } from "./views/Panel";
import { Popup } from "./views/Popup";
import { TrayMenu } from "./views/TrayMenu";
import { Welcome } from "./views/Welcome";

export default function App() {
  const view = viewFromLocation();
  const [w, setW] = useState<Widget | null>(null);
  const [intelligence, setIntelligence] = useState<Intelligence | null>(null);
  const [error, setError] = useState("");

  const refresh = useCallback(async () => {
    setW(await invoke<Widget>("widget_state"));
    if (view === "panel" || view === "welcome") {
      setIntelligence(await invoke<Intelligence>("intelligence_status"));
    }
  }, [view]);

  useEffect(() => {
    const report = (event: PromiseRejectionEvent) => {
      event.preventDefault();
      setError(String(event.reason));
    };
    window.addEventListener("unhandledrejection", report);
    refresh();
    // Hidden windows (a warm popup with no card, a closed panel) do not poll.
    // Showing a window fires visibilitychange, which refreshes it straight away.
    const t = setInterval(() => {
      if (!document.hidden) void refresh();
    }, 2500);
    const onVisible = () => {
      if (!document.hidden) void refresh();
    };
    document.addEventListener("visibilitychange", onVisible);
    // Rust also emits "shown" after every show(), so a warm window refreshes even
    // if the webview does not fire visibilitychange when it is shown again.
    let unlisten: Promise<(() => void) | undefined> = listen("shown", () => {
      void refresh();
    }).catch(() => undefined);
    return () => {
      clearInterval(t);
      document.removeEventListener("visibilitychange", onVisible);
      void unlisten.then((f) => f?.());
      window.removeEventListener("unhandledrejection", report);
    };
  }, [refresh]);

  const onDismissError = async () => {
    if (!error) await invoke("clear_error");
    setError("");
    await refresh();
  };

  if (!w) {
    if (view === "popup" || view === "menu") return <div className="popup-root" />;
    return <div className="loading">{error || "Loading..."}</div>;
  }

  if (view === "popup") return <Popup w={w} />;
  if (view === "menu") return <TrayMenu w={w} />;
  if (view === "welcome" || !w.consented) {
    return <Welcome w={w} refresh={refresh} error={error} onDismissError={() => void onDismissError()} />;
  }
  return (
    <Panel
      w={w}
      intelligence={intelligence}
      refresh={refresh}
      error={error}
      onDismissError={() => void onDismissError()}
      setError={setError}
    />
  );
}
