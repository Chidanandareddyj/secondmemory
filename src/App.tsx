import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { viewFromLocation } from "./nimbus";
import type { Widget } from "./types";
import { Panel } from "./views/Panel";
import { Popup } from "./views/Popup";
import { TrayMenu } from "./views/TrayMenu";
import { Welcome } from "./views/Welcome";

export default function App() {
  const view = viewFromLocation();
  const [w, setW] = useState<Widget | null>(null);
  const [browserOnline, setBrowserOnline] = useState(() => navigator.onLine);
  const [error, setError] = useState("");

  const refresh = useCallback(async () => {
    setW(await invoke<Widget>("widget_state"));
  }, []);

  useEffect(() => {
    const report = (event: PromiseRejectionEvent) => {
      event.preventDefault();
      setError(String(event.reason));
    };
    const online = () => {
      setBrowserOnline(true);
      void refresh();
    };
    const offline = () => {
      setBrowserOnline(false);
      if (view === "popup") void invoke("ui_connectivity_lost");
    };
    window.addEventListener("unhandledrejection", report);
    window.addEventListener("online", online);
    window.addEventListener("offline", offline);
    void refresh();
    // Hidden windows (a warm popup with no card, a closed panel) do not poll.
    // Showing a window fires visibilitychange, which refreshes it straight away.
    const timer = setInterval(() => {
      if (!document.hidden) void refresh();
    }, 2500);
    const onVisible = () => {
      if (!document.hidden) void refresh();
    };
    document.addEventListener("visibilitychange", onVisible);
    // Rust also emits "shown" after every show(), so a warm window refreshes even
    // if the webview does not fire visibilitychange when it is shown again.
    const unlisten = listen("shown", () => {
      void refresh();
    }).catch(() => undefined);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
      void unlisten.then((stop) => stop?.());
      window.removeEventListener("unhandledrejection", report);
      window.removeEventListener("online", online);
      window.removeEventListener("offline", offline);
    };
  }, [refresh, view]);

  const onDismissError = async () => {
    if (!error) await invoke("clear_error");
    setError("");
    await refresh();
  };

  if (!w) {
    if (view === "popup" || view === "menu") return <div className="popup-root" />;
    return <div className="loading">{error || "Loading..."}</div>;
  }

  // navigator.onLine catches device connectivity immediately; Widget.offline also
  // covers provider/service outages reported by the Rust pipeline.
  const offline = !browserOnline || w.offline === true;
  const current = offline === (w.offline === true) ? w : { ...w, offline };

  if (view === "popup") return <Popup w={current} />;
  if (view === "menu") return <TrayMenu w={current} />;
  if (view === "welcome" || !current.consented) {
    return <Welcome w={current} refresh={refresh} error={error} onDismissError={() => void onDismissError()} />;
  }
  return (
    <Panel
      w={current}
      refresh={refresh}
      error={error}
      onDismissError={() => void onDismissError()}
      setError={setError}
    />
  );
}
