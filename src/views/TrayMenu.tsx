import { invoke } from "@tauri-apps/api/core";
import { NimbusLive } from "./NimbusLive";
import { IconGear, IconOpen, IconPause, IconPlay, IconQuit } from "../icons";
import type { Widget } from "../types";

export function TrayMenu({ w }: { w: Widget }) {
  const capturing = w.capturing;
  const offline = w.offline === true;
  return (
    <div className="menu-root">
      <div className="menu ui">
        <div className="mh">
          <NimbusLive className="menu-live" pose="p1" mood={capturing ? "greet" : "sleepy"} shadow={false} />
          <b>Second Memory</b>
          <span>{capturing ? offline ? "Offline" : "Capturing" : "Paused"}</span>
        </div>
        <button className="mi hi" onClick={() => invoke("ui_open_panel")}>
          <IconOpen /> Open
        </button>
        <button
          className="mi"
          onClick={() => {
            void invoke("set_paused", { paused: capturing }).then(() => invoke("ui_hide_menu"));
          }}
        >
          {capturing ? <IconPause size={16} /> : <IconPlay size={16} />}
          {capturing ? "Pause capture" : "Resume capture"}
        </button>
        <button className="mi" onClick={() => invoke("ui_open_settings")}>
          <IconGear /> Settings
        </button>
        <button className="mi sep" onClick={() => invoke("ui_quit")}>
          <IconQuit /> Quit
        </button>
      </div>
    </div>
  );
}
