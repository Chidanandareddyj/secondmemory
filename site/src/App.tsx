import { useEffect, useRef, useState } from "react";
import hero from "./assets/nimbus/nimbus-hero-cut.webp";
import peek from "./assets/nimbus/nimbus-peek.webp";
import p1 from "./assets/nimbus/nimbus-p1.webp";
import p2 from "./assets/nimbus/nimbus-p2.webp";
import p3 from "./assets/nimbus/nimbus-p3.webp";
import p4 from "./assets/nimbus/nimbus-p4.webp";
import p5 from "./assets/nimbus/nimbus-p5.webp";
import p6 from "./assets/nimbus/nimbus-p6.webp";

const GH = "https://github.com/Chidanandareddyj/secondmemory";

const Barcode = () => {
  const bars = [2, 1, 3, 1, 2, 2, 1, 3, 1, 2, 1, 2, 3, 1, 2, 1, 3, 2, 1, 1, 2, 3, 1];
  const gaps = [2, 1, 2, 2, 3, 1, 2, 2, 1, 2, 3, 2, 1, 2, 2, 1, 3, 2, 1, 2, 2, 1, 2];
  let x = 0;
  const rects = bars.map((w, i) => {
    const el = <rect key={i} x={x} y={0} width={w} height={12} fill="#fff" />;
    x += w + (gaps[i] ?? 2);
    return el;
  });
  return (
    <svg width="64" height="12" viewBox="0 0 64 12" aria-hidden="true" style={{ display: "block" }}>
      {rects}
    </svg>
  );
};

const IconCopy = () => (
  <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <rect x="8" y="8" width="12" height="12" rx="3" />
    <path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2" />
  </svg>
);
const IconCheck = () => (
  <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M5 12.5l4.5 4.5L19 7.5" />
  </svg>
);
const IconX = () => (
  <svg width="13" height="13" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true">
    <path d="M2.5 2.5l7 7M9.5 2.5l-7 7" />
  </svg>
);
const IconArr = () => (
  <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M5 12h14M13 6l6 6-6 6" />
  </svg>
);

type TicketProps = {
  title: string;
  sub: string;
  copied?: boolean;
  onCopy?: () => void;
  onClose?: () => void;
  small?: boolean;
};

function Ticket({ title, sub, copied, onCopy, onClose, small }: TicketProps) {
  return (
    <div className={`tk${small ? " small" : ""}`} role="group" aria-label={`Suggestion: ${title}`}>
      <div className="main">
        <span className="lbl">A little note from Nimbus</span>
        <div className="ptitle">{title}</div>
        <div className="psub">{sub}</div>
      </div>
      <div className={`stub${copied ? " done" : ""}`}>
        {onClose && (
          <button className="px" aria-label="Close" onClick={onClose}>
            <IconX />
          </button>
        )}
        <button className="cp" onClick={onCopy} aria-label={copied ? "Copied" : `Copy: ${sub}`}>
          {copied ? <IconCheck /> : <IconCopy />}
        </button>
        <span className="cw">{copied ? "Copied" : "Copy"}</span>
        <span className="bc">
          <Barcode />
        </span>
      </div>
    </div>
  );
}

function Tray({ waiting, paused }: { waiting?: boolean; paused?: boolean }) {
  return (
    <div className="tray" aria-hidden="true">
      <span className="tray-clock">10:41</span>
      <span className="tray-icon">
        <img src={paused ? p5 : p1} alt="" width="22" height="22" />
        {waiting && <span className="waiting-dot" />}
      </span>
    </div>
  );
}

function ComposeWindow({ title, text, children }: { title: string; text: string; children?: React.ReactNode }) {
  return (
    <div className="compose">
      <div className="compose-bar">
        <span className="compose-title">{title}</span>
        <span className="compose-x" aria-hidden="true">
          <IconX />
        </span>
      </div>
      <div className="compose-body">
        <p className="compose-text">{text}</p>
        <p className="compose-line">
          <span className="caret" aria-hidden="true" />
        </p>
        {children}
      </div>
      <div className="compose-foot">
        <span className="send-pill">Send</span>
      </div>
    </div>
  );
}

const SCENES = {
  cold: {
    label: "Cold email",
    title: "Compose — Gmail",
    text: "New message. Cold outreach to clinics about patient intake. Send",
    ticket: { title: "Atlas", sub: "Atlas helps clinics automate patient intake and appointment scheduling." },
  },
  picnic: {
    label: "Picnic",
    title: "Compose — Gmail",
    text: "New message. Family picnic on Sunday. Send",
    ticket: null,
  },
  birthday: {
    label: "Birthday",
    title: "Birthday shopping for Maya",
    text: "Bakery menu and gift ideas",
    ticket: { title: "Maya", sub: "Maya prefers dark chocolate and almond cake for birthdays." },
  },
} as const;
type SceneKey = keyof typeof SCENES;

function Demo() {
  const [scene, setScene] = useState<SceneKey | null>(null);
  const [copied, setCopied] = useState(false);
  const [ignored, setIgnored] = useState(false);
  const [status, setStatus] = useState("Pick a scene. In this demo, Nimbus remembers Atlas, a clinic project, and what Maya likes for her birthday.");

  const pick = (key: SceneKey) => {
    setScene(key);
    setCopied(false);
    setIgnored(false);
    if (SCENES[key].ticket) window.dispatchEvent(new CustomEvent("nimbus:curious"));
    setStatus(
      SCENES[key].ticket
        ? `I think ${SCENES[key].ticket!.title} fits here.`
        : "No suggestion. Neither memory matches strongly enough."
    );
  };
  const reset = () => {
    setScene(null);
    setCopied(false);
    setIgnored(false);
    setStatus("Pick a scene. In this demo, Nimbus remembers Atlas, a clinic project, and what Maya likes for her birthday.");
  };
  const copy = async () => {
    if (!scene || !SCENES[scene].ticket) return;
    try {
      await navigator.clipboard.writeText(SCENES[scene].ticket!.sub);
    } catch {
      /* clipboard may be unavailable; the demo state still shows */
    }
    setCopied(true);
    window.dispatchEvent(new CustomEvent("nimbus:copy"));
    setStatus("Copied. Paste it wherever you like — I never send a message for you.");
  };
  const ignore = () => {
    setIgnored(true);
    setStatus("No problem. I'll wait quietly in the tray — see the little waiting dot.");
  };

  const current = scene ? SCENES[scene] : null;
  return (
    <div className="demo-wrap">
      <div className="demo-controls" role="group" aria-label="Choose a demo scene">
        {(Object.keys(SCENES) as SceneKey[]).map((key) => (
          <button key={key} className={`obtn big${scene === key ? " on" : ""}`} aria-pressed={scene === key} onClick={() => pick(key)}>
            {SCENES[key].label}
          </button>
        ))}
        <button className="obtn big" onClick={reset}>
          Try again
        </button>
      </div>

      <div className="desktop demo-desktop">
        {current ? (
          <ComposeWindow title={current.title} text={current.text}>
            {current.ticket && !ignored && (
              <div className="demo-pop pop-in">
                <Ticket title={current.ticket.title} sub={current.ticket.sub} copied={copied} onCopy={copy} onClose={ignore} />
                <img className="demo-peek" src={copied ? p4 : p3} alt="" width="120" height="105" />
                <button className="quiet ignore-btn" onClick={ignore}>
                  Ignore
                </button>
              </div>
            )}
            {!current.ticket && (
              <div className="quiet-note pop-in">
                <img src={p6} alt="" width="72" height="69" />
                <p>
                  <b>All quiet.</b> No suggestion. Neither memory matches strongly enough.
                </p>
              </div>
            )}
            {ignored && (
              <div className="quiet-note pop-in">
                <img src={peek} alt="" width="96" height="82" />
                <p>
                  <b>Okay, I'll wait.</b> The suggestion stays in the tray until you open the panel.
                </p>
              </div>
            )}
          </ComposeWindow>
        ) : (
          <div className="demo-empty">
            <img src={p2} alt="" width="150" height="149" />
            <p>
              This is the same <b>“Try a recommendation”</b> demo that ships with the app, using its sample data.
              <br />
              Pick <b>Cold email</b>, <b>Picnic</b> or <b>Birthday</b> above.
            </p>
          </div>
        )}
        <Tray waiting={ignored} />
      </div>
      <p className="demo-status" role="status" aria-live="polite">
        {status}
      </p>
      <p className="sample-note">Sample data: Atlas and Maya are fictional memories from the app's built-in demo. Nothing here is captured or sent.</p>
    </div>
  );
}

const TABS = [
  {
    id: "local",
    label: "Local memories",
    note: "Grouped from your recent work and everyday activity on this device. Dismiss hides a suggestion for a day.",
    rows: [
      { eyebrow: "Project", title: "Atlas", body: "Atlas helps clinics automate patient intake and appointment scheduling.", src: "Sample memory · from the built-in demo" },
      { eyebrow: "Preference", title: "Maya", body: "Maya prefers dark chocolate and almond cake for birthdays.", src: "Sample memory · from the built-in demo" },
    ],
  },
  {
    id: "snapshots",
    label: "Snapshots",
    note: "What I saw on your screen, saved as you worked.",
    rows: [
      { eyebrow: "Browser", title: "Compose — Gmail", body: "New message. Cold outreach to clinics about patient intake. Send", src: "Sample snapshot" },
      { eyebrow: "Browser", title: "Birthday shopping for Maya", body: "Bakery menu and gift ideas", src: "Sample snapshot" },
    ],
  },
  {
    id: "reminders",
    label: "Reminders",
    note: "Reminders I saved for you.",
    rows: [{ eyebrow: "Reminder", title: "Reminders you save will show up here.", body: "Scheduled local reminders continue while capture is paused.", src: "" }],
  },
  {
    id: "cloud",
    label: "Cloud",
    note: "Optional. Nothing here is needed for local recall.",
    rows: [
      { eyebrow: "Cloud", title: "Summaries and Supermemory", body: "With keys you configure, eligible captured text can go to your model providers and Supermemory. Without keys, recall still works locally.", src: "" },
    ],
  },
] as const;

function PanelDemo() {
  const [tab, setTab] = useState<(typeof TABS)[number]["id"]>("local");
  const [paused, setPaused] = useState(false);
  const active = TABS.find((t) => t.id === tab)!;
  return (
    <div className="panel-demo">
      <div className={`panel grid-bg${paused ? " sleep" : ""}`}>
        <div className="phd">
          <img className="ch" src={paused ? p5 : p1} alt="" width="150" height="148" />
          {paused && (
            <>
              <span className="zzz" style={{ left: 150, top: 26, fontSize: 26 }} aria-hidden="true">z</span>
              <span className="zzz" style={{ left: 170, top: 8, fontSize: 18 }} aria-hidden="true">z</span>
            </>
          )}
          <div className="hi">
            <span className="lbl">
              Second Memory · <span className={paused ? "dotst off" : "dotst"} />
              {paused ? "Paused" : "Capturing"}
            </span>
            <b>
              {paused ? (
                <>Shh, I'm <em>napping</em></>
              ) : (
                <>Hi, I'm <em>Nimbus</em></>
              )}
            </b>
            <span>{paused ? "Nothing is being saved right now" : "I remember things for you"}</span>
          </div>
        </div>
        <div className="pbody">
          <div className="tear" />
          {paused ? (
            <div className="paused-note">
              <div className="t">
                <b>
                  Second Memory is <em>paused</em>
                </b>
                <span>Your saved memories are still here. Resume whenever you like.</span>
              </div>
              <button className="bpill blue" onClick={() => setPaused(false)}>
                Resume
              </button>
            </div>
          ) : (
            <>
              <div className="tabs" role="tablist" aria-label="Panel tabs">
                {TABS.map((t) => (
                  <button
                    key={t.id}
                    role="tab"
                    aria-selected={tab === t.id}
                    className={tab === t.id ? "on" : ""}
                    onClick={() => setTab(t.id)}
                  >
                    {t.label}
                  </button>
                ))}
              </div>
              <div className="sheet" role="tabpanel" aria-label={active.label}>
                <div className="note">{active.note}</div>
                {active.rows.map((r) => (
                  <div className="mem2" key={r.title}>
                    <div className="eyebrow">{r.eyebrow}</div>
                    <h3>{r.title}</h3>
                    <p>{r.body}</p>
                    {r.src && <div className="srcl">{r.src}</div>}
                  </div>
                ))}
              </div>
            </>
          )}
        </div>
      </div>
      <div className="panel-side">
        <h3>
          The panel is where each note <em>opens up</em>
        </h3>
        <p>
          Left-click the tray icon to see the current note and where it came from, then browse{" "}
          <b>Local memories</b>, <b>Snapshots</b>, <b>Reminders</b> and the optional <b>Cloud</b> settings.
        </p>
        <p>Right-click for Open, Pause or Resume capture, Settings and Quit.</p>
        <button className="obtn big" onClick={() => { const v = !paused; setPaused(v); window.dispatchEvent(new CustomEvent(v ? "nimbus:sleepy" : "nimbus:wake")); }} aria-pressed={paused}>
          {paused ? "Resume capture" : "See the paused state"}
        </button>
      </div>
    </div>
  );
}

/* Animated Nimbus: a layered vector recreation of the painted art (cloud
   body, blue underside, star tuft, glossy eyes, cheeks, arms, feet), each
   piece animated procedurally — breathing, blinking, eye-tracking, hops
   with squash-and-stretch, expressions. The static sections keep the
   original painted PNGs; only the travelling companion is vector.
   Enhancement only: no-JS / reduced-motion keep the static page. */
function NimbusSvg() {
  return (
    <svg className="nc" viewBox="0 0 200 182" width="130" height="118" aria-hidden="true">
      <defs>
        <linearGradient id="nc-body" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#ffffff" />
          <stop offset="52%" stopColor="#fdfaf3" />
          <stop offset="74%" stopColor="#dbe9f7" />
          <stop offset="100%" stopColor="#a9c8ea" />
        </linearGradient>
        <radialGradient id="nc-cheek" cx="0.5" cy="0.5" r="0.5">
          <stop offset="0%" stopColor="#f6c9a8" stopOpacity="0.55" />
          <stop offset="100%" stopColor="#f6c9a8" stopOpacity="0" />
        </radialGradient>
        <linearGradient id="nc-star" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#fff6e8" />
          <stop offset="100%" stopColor="#d9c9ae" />
        </linearGradient>
      </defs>
      <ellipse cx="100" cy="176" rx="52" ry="7" fill="rgba(40,55,90,.14)" />
      <g className="nc-all">
        <g className="nc-foot nc-foot-l">
          <ellipse cx="72" cy="168" rx="19" ry="11" fill="#eef4fb" stroke="rgba(60,70,95,.35)" strokeWidth="1.6" />
          <ellipse cx="72" cy="164" rx="12" ry="6" fill="#ffffff" />
        </g>
        <g className="nc-foot nc-foot-r">
          <ellipse cx="130" cy="168" rx="19" ry="11" fill="#e8f1fa" stroke="rgba(60,70,95,.35)" strokeWidth="1.6" />
          <ellipse cx="130" cy="164" rx="12" ry="6" fill="#ffffff" />
        </g>
        <g className="nc-arm nc-arm-l">
          <ellipse cx="18" cy="118" rx="16" ry="22" fill="url(#nc-body)" stroke="rgba(60,70,95,.28)" strokeWidth="1.6" transform="rotate(24 24 118)" />
        </g>
        <g className="nc-arm nc-arm-r">
          <ellipse cx="183" cy="116" rx="16" ry="22" fill="url(#nc-body)" stroke="rgba(60,70,95,.28)" strokeWidth="1.6" transform="rotate(-24 177 116)" />
        </g>
        <g className="nc-body">
          <path
            d="M100 12
               C112 4 132 8 142 20 C158 16 174 28 176 44
               C190 52 196 70 188 84 C198 98 194 118 182 126
               C188 144 174 158 156 160 L48 160 C30 158 16 144 22 128
               C8 118 8 96 20 86 C10 70 18 50 34 44
               C38 26 56 16 70 22 C76 10 90 6 100 12 Z"
            fill="url(#nc-body)"
            stroke="rgba(60,70,95,.32)"
            strokeWidth="1.8"
            strokeLinejoin="round"
          />
          <ellipse cx="66" cy="52" rx="34" ry="20" fill="#ffffff" opacity="0.75" />
          <ellipse cx="140" cy="66" rx="24" ry="15" fill="#ffffff" opacity="0.55" />
          <path d="M30 128 C60 142 140 142 172 126 C176 144 164 158 146 160 L56 160 C38 158 26 144 30 128 Z" fill="#9ec2e8" opacity="0.55" />
        </g>
        <g className="nc-star">
          <path
            d="M52 22 L58 36 L73 37 L62 46 L66 60 L52 52 L39 60 L43 46 L32 37 L47 36 Z"
            fill="url(#nc-star)"
            stroke="rgba(90,80,60,.4)"
            strokeWidth="1.6"
            strokeLinejoin="round"
          />
          <path d="M43 46 L52 52 L66 60 L62 46 L73 37 L58 36 L52 22 L52 52 Z" fill="#8fa3ba" opacity="0.35" />
        </g>
        <g className="nc-face">
          <ellipse cx="52" cy="122" rx="15" ry="10" fill="url(#nc-cheek)" />
          <ellipse cx="150" cy="122" rx="15" ry="10" fill="url(#nc-cheek)" />
          <g className="nc-eyes">
            <g className="nc-eye nc-eye-l">
              <ellipse cx="74" cy="102" rx="15" ry="17" fill="#14161f" />
              <ellipse cx="74" cy="113" rx="12" ry="6.5" fill="#5d718c" opacity="0.8" />
              <g className="nc-pupil">
                <circle cx="80" cy="97" r="4.6" fill="#ffffff" />
                <circle cx="70" cy="103" r="2" fill="#ffffff" opacity="0.9" />
              </g>
            </g>
            <g className="nc-eye nc-eye-r">
              <ellipse cx="129" cy="102" rx="15" ry="17" fill="#14161f" />
              <ellipse cx="129" cy="113" rx="12" ry="6.5" fill="#5d718c" opacity="0.8" />
              <g className="nc-pupil">
                <circle cx="131" cy="97" r="4.6" fill="#ffffff" />
                <circle cx="121" cy="103" r="2" fill="#ffffff" opacity="0.9" />
              </g>
            </g>
          </g>
          <g className="nc-eyes-happy" opacity="0">
            <path d="M63 106 Q76 92 89 106" fill="none" stroke="#14161f" strokeWidth="4.4" strokeLinecap="round" />
            <path d="M114 106 Q127 92 140 106" fill="none" stroke="#14161f" strokeWidth="4.4" strokeLinecap="round" />
          </g>
          <path className="nc-mouth-smile" d="M94 118 Q101 124 108 118" fill="none" stroke="#3a4157" strokeWidth="3" strokeLinecap="round" />
          <g className="nc-mouth-open" opacity="0">
            <path d="M92 116 Q101 132 110 116 Q101 121 92 116 Z" fill="#4a3a3a" />
            <ellipse cx="101" cy="122" rx="4.4" ry="2.6" fill="#e88a8a" />
          </g>
        </g>
        <g className="nc-zzz" opacity="0" fill="#2f55d4" fontFamily="Nunito, sans-serif" fontWeight="800">
          <text className="nc-z1" x="158" y="52" fontSize="17">z</text>
          <text className="nc-z2" x="172" y="36" fontSize="13">z</text>
        </g>
      </g>
    </svg>
  );
}

type Expr = "normal" | "happy" | "curious" | "sleepy" | "wave";
const POSE_EXPR: Record<string, Expr> = {
  hero: "wave", p2: "curious", p1: "normal", p3: "curious", p6: "sleepy", peek: "normal",
};

function Companion() {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const el = ref.current;
    if (!el) return;
    const q = (s: string) => el.querySelector<SVGGElement>(s)!;
    const all = q(".nc-all"), body = q(".nc-body"), face = q(".nc-face"),
      eyes = q(".nc-eyes"), eyesHappy = q(".nc-eyes-happy"),
      mouthSmile = q(".nc-mouth-smile"), mouthOpen = q(".nc-mouth-open"),
      armL = q(".nc-arm-l"), armR = q(".nc-arm-r"),
      footL = q(".nc-foot-l"), footR = q(".nc-foot-r"),
      star = q(".nc-star"), zzz = q(".nc-zzz");
    const pupils = Array.from(el.querySelectorAll<SVGGElement>(".nc-pupil"));
    document.body.classList.add("companion-on");

    type Key = { s: number; x: number; y: number; w: number; expr: Expr; docTop: number };
    let cached: Key[] | null = null;
    const keys = (): Key[] => {
      if (cached) return cached;
      const vh = window.innerHeight;
      const max = document.documentElement.scrollHeight - vh;
      const sy = window.scrollY;
      cached = Array.from(document.querySelectorAll<HTMLElement>("[data-anchor]")).map((a) => {
        let r = a.getBoundingClientRect();
        if (r.width === 0 && a.dataset.anchorFallback) {
          const f = document.querySelector(a.dataset.anchorFallback)!.getBoundingClientRect();
          const w = Math.min(84, f.width * 0.22);
          r = new DOMRect(f.right - w - 14, f.top + 14, w, w * 0.95);
        }
        const docTop = r.top + sy;
        const s = Math.max(0, Math.min(max, docTop + r.height / 2 - vh * 0.45));
        return { s, x: r.left, y: docTop - s, w: window.innerWidth <= 700 ? Math.min(r.width, 84) : r.width, expr: POSE_EXPR[a.dataset.pose || "p1"] || "normal", docTop };
      }).sort((a, b) => a.s - b.s)
        .map((k, i, arr) => {
          if (i > 0 && k.s < arr[i - 1].s + 240) {
            k.s = Math.min(max, arr[i - 1].s + 240);
            k.y = k.docTop - k.s;
          }
          return k;
        });
      return cached;
    };
    const invalidate = () => { cached = null; };
    const target = (sy: number) => {
      const ks = keys();
      if (sy <= ks[0].s) return { x: ks[0].x, y: ks[0].y, w: ks[0].w, expr: ks[0].expr, hop: 0 };
      for (let i = 1; i < ks.length; i++) {
        if (sy <= ks[i].s) {
          const a = ks[i - 1], b = ks[i];
          const t = (sy - a.s) / Math.max(1, b.s - a.s);
          const e = t * t * (3 - 2 * t);
          const dist = Math.hypot(b.x - a.x, b.y - a.y);
          return {
            x: a.x + (b.x - a.x) * e,
            y: a.y + (b.y - a.y) * e,
            w: a.w + (b.w - a.w) * e,
            expr: (t < 0.12 ? a.expr : t > 0.88 ? b.expr : "normal") as Expr,
            hop: Math.sin(Math.PI * t) * Math.min(64, 18 + dist * 0.16),
          };
        }
      }
      const last = ks[ks.length - 1];
      return { x: last.x, y: last.y, w: last.w, expr: last.expr, hop: 0 };
    };

    // state
    let pos: { x: number; y: number; w: number } | null = null;
    let vel = { x: 0, y: 0, w: 0 };
    let expr: Expr = "wave";
    let exprUntil = performance.now() + 2600;
    let anchorExpr: Expr = "wave";
    let blinkAt = performance.now() + 1800;
    let lookAt = performance.now() + 3200;
    let look = { x: 0, y: 0 };
    let pointer: { x: number; y: number } | null = null;
    let raf = 0;
    let last = performance.now();
    const setExpr = (e: Expr, ms: number) => { expr = e; exprUntil = performance.now() + ms; };
    const onCopy = () => setExpr("happy", 2800);
    const onCurious = () => setExpr("curious", 2400);
    const onSleepy = () => setExpr("sleepy", 6000);
    const onWake = () => setExpr("wave", 1800);
    const onPointer = (ev: PointerEvent) => { pointer = { x: ev.clientX, y: ev.clientY }; };
    window.addEventListener("nimbus:copy", onCopy);
    window.addEventListener("nimbus:curious", onCurious);
    window.addEventListener("nimbus:sleepy", onSleepy);
    window.addEventListener("nimbus:wake", onWake);
    window.addEventListener("pointermove", onPointer, { passive: true });
    window.addEventListener("resize", invalidate);
    window.addEventListener("click", invalidate, true);

    const frame = (now: number) => {
      raf = requestAnimationFrame(frame);
      if (document.hidden) { last = now; return; }
      const dt = Math.min(0.05, (now - last) / 1000);
      if (dt < 0.03 && Math.hypot(vel.x, vel.y) < 30 && expr === "normal") return;
      last = now;
      const t = target(window.scrollY);
      if (t.expr !== anchorExpr) {
        anchorExpr = t.expr;
        if (now > exprUntil) setExpr(anchorExpr, anchorExpr === "wave" ? 2600 : 1200);
      }
      if (now > exprUntil && expr !== anchorExpr) expr = anchorExpr;
      if (!pos) pos = { x: t.x, y: t.y, w: t.w };
      // spring follow (slightly under-damped for a soft, alive settle)
      const k = 42, c = 11.5;
      vel.x += ((t.x - pos.x) * k - vel.x * c) * dt;
      vel.y += ((t.y - pos.y) * k - vel.y * c) * dt;
      vel.w += ((t.w - pos.w) * k - vel.w * c) * dt;
      pos.x += vel.x * dt; pos.y += vel.y * dt; pos.w += vel.w * dt;
      const speed = Math.hypot(vel.x, vel.y);
      const travelling = speed > 26;
      const time = now / 1000;

      // idle life
      const sleepy = expr === "sleepy";
      const breath = Math.sin(time * (sleepy ? 1.1 : 1.9)) * (sleepy ? 0.016 : 0.011);
      const bob = travelling ? 0 : Math.sin(time * 1.9) * 2.2;
      let hopY = -t.hop;
      let squashX = 1 + breath, squashY = 1 - breath;
      if (travelling) {
        const stretch = Math.min(0.16, speed / 2600);
        squashY += stretch; squashX -= stretch * 0.6;
      }
      if (expr === "happy") {
        const b = Math.abs(Math.sin(time * 7.5));
        hopY -= b * 16;
        squashY += (b - 0.5) * 0.14; squashX -= (b - 0.5) * 0.09;
      }
      if (sleepy) { squashY *= 0.95; squashX *= 1.03; }
      const lean = Math.max(-11, Math.min(11, vel.x * 0.022));
      const tilt = expr === "curious" ? Math.sin(time * 2.4) * 5 + 4
        : sleepy ? 3.5 : Math.sin(time * 0.7) * 1.6;

      el.style.transform =
        `translate3d(${pos.x}px, ${pos.y + bob + hopY}px, 0) rotate(${lean}deg) scale(${pos.w / 130})`;
      el.style.opacity = "1";
      all.style.transform = `rotate(${tilt}deg) scale(${squashX}, ${squashY})`;
      body.style.transform = `scale(${1 + breath * 0.7}, ${1 - breath * 0.7})`;
      star.style.transform = `rotate(${Math.sin(time * 2.1) * (expr === "happy" ? 14 : 5)}deg)`;

      // blink + expressions
      let eyeScaleY = 1;
      if (now > blinkAt) {
        const p = (now - blinkAt) / 210;
        if (p >= 1) { blinkAt = now + 2400 + Math.random() * 2600; }
        else eyeScaleY = Math.max(0.08, Math.abs(p * 2 - 1));
      }
      if (sleepy) eyeScaleY = Math.min(eyeScaleY, 0.16 + Math.sin(time * 1.1) * 0.05);
      const happy = expr === "happy";
      eyes.style.opacity = happy ? "0" : "1";
      eyesHappy.style.opacity = happy ? "1" : "0";
      mouthSmile.style.opacity = happy ? "0" : "1";
      mouthOpen.style.opacity = happy ? "1" : "0";
      eyes.style.transform = `scale(${expr === "curious" ? 1.14 : 1}, ${eyeScaleY})`;
      zzz.style.opacity = sleepy ? String(0.45 + Math.sin(time * 1.6) * 0.4) : "0";
      zzz.style.transform = `translateY(${Math.sin(time * 1.6) * -3}px)`;

      // gaze: cursor first, else wander; scroll direction while travelling
      let gx = look.x, gy = look.y;
      if (pointer && pos) {
        const cx = pos.x + pos.w / 2, cy = pos.y + pos.w * 0.42;
        gx = Math.max(-1, Math.min(1, (pointer.x - cx) / 340));
        gy = Math.max(-1, Math.min(1, (pointer.y - cy) / 300));
      } else if (now > lookAt) {
        lookAt = now + 2600 + Math.random() * 3000;
        look = { x: (Math.random() * 2 - 1) * 0.8, y: (Math.random() * 2 - 1) * 0.5 };
      }
      if (travelling) { gx = Math.max(-1, Math.min(1, vel.x / 420)); gy = Math.max(-1, Math.min(1, vel.y / 520)); }
      pupils.forEach((p) => { p.style.transform = `translate(${gx * 3.4}px, ${gy * 2.6}px)`; });
      face.style.transform = `translate(${gx * 2.4}px, ${gy * 1.8}px)`;

      // arms + feet
      const patter = travelling ? Math.sin(time * 17) : 0;
      footL.style.transform = `translateY(${Math.max(0, patter) * -4}px) rotate(${patter * 9}deg)`;
      footR.style.transform = `translateY(${Math.max(0, -patter) * -4}px) rotate(${-patter * 9}deg)`;
      if (expr === "wave" || happy) {
        armR.style.transform = `rotate(${-128 + Math.sin(time * 9) * 24}deg)`;
        armL.style.transform = `rotate(${happy ? -30 + Math.sin(time * 7.5) * 16 : Math.sin(time * 1.9) * 5}deg)`;
      } else if (travelling) {
        armL.style.transform = `rotate(${patter * 22 - 12}deg)`;
        armR.style.transform = `rotate(${-patter * 22 + 12}deg)`;
      } else {
        armL.style.transform = `rotate(${Math.sin(time * 1.9) * 5}deg)`;
        armR.style.transform = `rotate(${Math.sin(time * 1.9 + 1) * -5}deg)`;
      }
    };
    raf = requestAnimationFrame(frame);
    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener("nimbus:copy", onCopy);
      window.removeEventListener("nimbus:curious", onCurious);
      window.removeEventListener("nimbus:sleepy", onSleepy);
      window.removeEventListener("nimbus:wake", onWake);
      window.removeEventListener("pointermove", onPointer);
      window.removeEventListener("resize", invalidate);
      window.removeEventListener("click", invalidate, true);
      document.body.classList.remove("companion-on");
    };
  }, []);
  return (
    <div className="companion" ref={ref} aria-hidden="true">
      <NimbusSvg />
    </div>
  );
}


export default function App() {
  useEffect(() => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const els = document.querySelectorAll<HTMLElement>(".section, .footer");
    const io = new IntersectionObserver(
      (entries) => entries.forEach((e) => {
        if (e.isIntersecting) { e.target.classList.add("in"); io.unobserve(e.target); }
      }),
      { threshold: 0.08 },
    );
    els.forEach((el) => { el.classList.add("reveal"); io.observe(el); });
    return () => io.disconnect();
  }, []);
  return (
    <>
      <a className="skip" href="#try-it">
        Skip to the demo
      </a>
      <header className="topbar">
        <a className="wordmark" href="#top" aria-label="Second Memory home">
          <img src={p1} alt="" width="34" height="34" />
          <span>Second Memory</span>
        </a>
        <nav aria-label="Page sections">
          <a href="#how-it-works">How it works</a>
          <a href="#try-it">Try it</a>
          <a href="#privacy">Privacy</a>
          <a href="#faq">FAQ</a>
          <a href={GH}>GitHub</a>
        </nav>
        <a className="bpill" href={GH}>
          View on GitHub <IconArr />
        </a>
      </header>

      <main id="top">
        <section className="hero wrap">
          <div className="hero-text">
            <span className="lbl hero-lbl">A little helper in your Windows tray</span>
            <h1>
              Hi, I'm <em>Nimbus</em>.<br />I keep the details
              <br />
              you'd otherwise go looking for.
            </h1>
            <p className="lede">
              The project you left halfway, the decision from last week. I notice them from your Windows tray and bring
              the right one back under your cursor.
            </p>
            <div className="hero-cta">
              <a className="bpill big" href={GH}>
                View on GitHub <IconArr />
              </a>
              <a className="obtn big" href="#try-it">
                Try the demo
              </a>
            </div>
            <p className="hero-note">It works on your own device, with no API keys. There's no installer yet, so for now the code lives on GitHub.</p>
          </div>
          <div className="desktop hero-desktop" aria-label="Illustration: a compose window with a Nimbus suggestion ticket under the text cursor">
            <ComposeWindow title="Compose — Gmail" text="New message. Cold outreach to clinics about patient intake. Send">
              <div className="demo-pop">
                <Ticket title="Atlas" sub="Atlas helps clinics automate patient intake and appointment scheduling." />
                <img className="demo-peek" src={p3} alt="" width="120" height="105" />
              </div>
            </ComposeWindow>
            <img className="hero-nimbus anchor-static" data-anchor data-pose="hero" fetchPriority="high" src={hero} alt="" width="190" height="168" />
            <Tray />
          </div>
        </section>

        <section className="wrap section" id="try-it">
          <span className="companion-perch perch-try" data-anchor data-pose="p2" aria-hidden="true" />
          <span className="lbl sec-lbl">Try it</span>
          <h2>
            A small note, only when it <em>belongs</em>
          </h2>
          <p className="sec-lede">
            When what you're writing matches something I remember, a note appears. When it doesn't, I stay quiet. Try the
            three scenes from the app's own demo and see the difference.
          </p>
          <Demo />
        </section>

        <section className="wrap section" id="how-it-works">
          <span className="lbl sec-lbl">How it works</span>
          <h2>
            From what you worked on to the note you <em>need</em>
          </h2>
          <div className="steps">
            <article className="step">
              <img className="anchor-static" data-anchor data-pose="p1" src={p1} alt="" width="110" height="109" />
              <span className="lbl">Step one</span>
              <h3>I pay attention from the tray</h3>
              <p>
                Once you turn it on, I read the text that's visible in the window you're using, and I keep what's worth
                remembering: projects, decisions, preferences, plans and references. It stays on your device unless you turn on the optional cloud features.
              </p>
              <Tray />
            </article>
            <article className="step">
              <img className="anchor-static" data-anchor data-pose="p3" src={p3} alt="" width="124" height="109" />
              <span className="lbl">Step two</span>
              <h3>The note shows up where you're writing</h3>
              <p>
                When the screen in front of you matches something I kept, a small note appears just under your cursor, with one
                line and a Copy button. If the match is weak, nothing appears, so I'm never in your way.
              </p>
              <Ticket small title="Maya" sub="Maya prefers dark chocolate and almond cake for birthdays." />
            </article>
            <article className="step">
              <img className="anchor-static" data-anchor data-pose="p2" src={p2} alt="" width="110" height="109" />
              <span className="lbl">Step three</span>
              <h3>Open the panel for everything behind it</h3>
              <p>
                The panel shows the current note along with what it came from: your saved memories, snapshots of what was on
                screen, and reminders. I only hand you the words. What you paste, and where, is always up to you.
              </p>
              <div className="mini-tabs" aria-hidden="true">
                <span className="on">Local memories</span>
                <span>Snapshots</span>
                <span>Reminders</span>
                <span>Cloud</span>
              </div>
            </article>
          </div>
        </section>

        <section className="wrap section" id="panel">
          <span className="companion-perch perch-panel" data-anchor data-pose="p1" aria-hidden="true" />
          <span className="lbl sec-lbl">Inside the panel</span>
          <h2>
            Everything I've kept, in <em>one</em> place
          </h2>
          <PanelDemo />
        </section>

        <section className="wrap section" id="privacy">
          <span className="lbl sec-lbl">Privacy</span>
          <h2>
            What I notice <em>stays with you</em>
          </h2>
          <div className="privacy-card">
            <ul className="facts">
              <li>Remembering happens on your own computer, and your memories stay stored there, with no API keys.</li>
              <li>On Windows, saved keys and captured content are protected with user-scoped DPAPI.</li>
              <li>Cloud summaries, model providers and Supermemory are optional. When you configure them, they send eligible captured text to those services.</li>
              <li>Pause stops me from noticing anything new until you resume.</li>
              <li>Add an app to the denylist and I skip it from then on.</li>
              <li>You can forget any memory whenever you like, and deleting a graph document asks you to confirm first.</li>
            </ul>
            <div className="warn">
              <p>
                <b>The honest limits, from the welcome screen:</b> the app skips input controls, but OCR can pick up passwords or
                one-time codes that are visible on screen as pixels. Free model endpoints may train on submitted text. Pause or use
                the denylist before viewing sensitive content.
              </p>
            </div>
            <img className="privacy-nimbus anchor-static" data-anchor data-pose="p6" data-anchor-fallback=".privacy-card" src={p6} alt="" width="130" height="124" />
          </div>
        </section>

        <section className="wrap section" id="faq">
          <span className="companion-perch perch-faq" data-anchor data-pose="peek" aria-hidden="true" />
          <span className="lbl sec-lbl">FAQ</span>
          <h2>
            A few things you might <em>wonder</em>
          </h2>
          <div className="faq">
            <details>
              <summary>Which operating system does it support?</summary>
              <p>Windows. Second Memory lives in the Windows tray, and a companion extension for Chrome and Edge helps it read browser pages.</p>
            </details>
            <details>
              <summary>Do I need API keys?</summary>
              <p>
                No. Remembering your work and bringing it back happens on your device, with no keys at all. Keys only matter if
                you choose to turn on the optional cloud features: summaries, model providers and Supermemory.
              </p>
            </details>
            <details>
              <summary>What does it capture?</summary>
              <p>
                Only after you turn it on: the text that's visible in the window you're using and on browser pages. It skips what
                you type into browser fields, and it sorts what it sees into projects, decisions, preferences, plans and
                references.
              </p>
            </details>
            <details>
              <summary>Does it send messages for me?</summary>
              <p>No. A note comes with a Copy button, and that's as far as I go. What you paste, and where, is always up to you.</p>
            </details>
            <details>
              <summary>What does pausing do?</summary>
              <p>
                Pausing stops me from noticing anything new, cancels background AI work and holds uploads until you resume. It can't
                pull back requests that were already sent. Your scheduled reminders keep going, and everything I've saved stays where it is.
              </p>
            </details>
            <details>
              <summary>How do I stop it from seeing certain apps?</summary>
              <p>
                Add them to the denylist in Settings. From then on I skip those apps, though anything I already saved from them stays
                until you forget it.
              </p>
            </details>
            <details>
              <summary>What is the browser companion?</summary>
              <p>
                An extension for Chrome and Edge that samples the focused page and skips hidden and editable elements, so browser
                capture and URL exclusions work properly. The README explains how to load it unpacked and register the native host.
              </p>
            </details>
            <details>
              <summary>How do I run it from source?</summary>
              <p>
                Install Rust (stable MSVC), Visual Studio C++ Build Tools with a Windows SDK, WebView2 and Node 22.12+. Then run{" "}
                <code>npm ci</code> and <code>npm run tauri dev</code>. Start capture only when you are ready. Full steps are in the{" "}
                <a href={GH}>README on GitHub</a>.
              </p>
            </details>
          </div>
        </section>
      </main>

      <Companion />
      <footer className="footer">
        <img className="anchor-static" data-anchor data-pose="peek" src={peek} alt="" width="110" height="94" />
        <p className="foot-name">Second Memory</p>
        <p>
          Made by <a href="https://www.chidanandareddy.tech/">Chidananda Reddy Jonnala</a>
        </p>
        <p>
          <a href={GH}>View on GitHub</a>
        </p>
      </footer>
    </>
  );
}
