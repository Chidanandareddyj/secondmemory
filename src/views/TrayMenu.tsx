import { invoke } from "@tauri-apps/api/core";
import { nimbus } from "../nimbus";
import { IconGear, IconOpen, IconPause, IconPlay, IconQuit } from "../icons";
import type { Widget } from "../types";

export function TrayMenu({ w }: { w: Widget }) {
  const capturing = w.capturing;
  return (
    <div className="menu-root">
      <div className="menu ui">
        <div className="mh">
          <img src={nimbus.p1} alt="" />
          <b>Second Memory</b>
          <span>{capturing ? "Capturing" : "Paused"}</span>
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
