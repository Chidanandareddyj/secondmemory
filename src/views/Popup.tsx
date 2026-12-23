import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { nimbus } from "../nimbus";
import { Barcode, IconCheck, IconCopy, IconX } from "../icons";
import { cardFromWidget, type SuggestionCard, type Widget } from "../types";

async function copyCard(card: SuggestionCard) {
  if (card.copyValue) {
    const v = await invoke<string>("copy_value", { value: card.copyValue });
    await navigator.clipboard.writeText(v);
  } else {
    await navigator.clipboard.writeText(card.copyText);
  }
}

export function Popup({ w }: { w: Widget }) {
  const card = cardFromWidget(w);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    setCopied(false);
  }, [card?.id]);

  if (!card) {
    return <div className="popup-root" />;
  }

  const onCopy = async () => {
    await copyCard(card);
    setCopied(true);
    await invoke("ui_popup_copied");
  };

  return (
    <div className="popup-root">
      <div className="pop ui" id="pop">
        <div className="card tk">
          <div className="main">
            <span className="lbl">A little note from Nimbus</span>
            <div className="ptitle">{card.title}</div>
            <div className="psub">{card.subtitle}</div>
          </div>
          <div className={copied ? "stub done" : "stub"}>
            <button className="px" aria-label="Close" onClick={() => invoke("ui_ignore_popup")}>
              <IconX size={13} />
            </button>
            <button className="cp" onClick={() => void onCopy()} aria-label={copied ? "Copied" : "Copy"}>
              {copied ? <IconCheck size={22} /> : <IconCopy size={19} />}
            </button>
            <span className="cw">{copied ? "Copied" : "Copy"}</span>
            <span className="bc">
              <Barcode color="#fff" height={12} />
            </span>
          </div>
        </div>
      </div>
      <img className={copied ? "peek happy" : "peek"} src={copied ? nimbus.p4 : nimbus.p3} alt="" />
    </div>
  );
}
