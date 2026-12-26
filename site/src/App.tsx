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
              This is a small demo with sample data. The real app asks your AI model to decide.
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
      <p className="sample-note">Sample data: Atlas and Maya are fictional memories. Nothing here is captured or sent.</p>
    </div>
  );
}

const TABS = [
  {
    id: "local",
    label: "Local memories",
    note: "Grouped from your recent work and everyday activity on this device.",
    rows: [
      { eyebrow: "Project", title: "Atlas", body: "Atlas helps clinics automate patient intake and appointment scheduling.", src: "Sample memory · from the built-in demo" },
      { eyebrow: "Preference", title: "Maya", body: "Maya prefers dark chocolate and almond cake for birthdays.", src: "Sample memory · from the built-in demo" },
    ],
  },
  {
    id: "snapshots",
    label: "Snapshots",
    note: "What I saw on your screen, saved on this device for 90 days.",
    rows: [
      { eyebrow: "Browser", title: "Compose — Gmail", body: "New message. Cold outreach to clinics about patient intake. Send", src: "Sample snapshot" },
      { eyebrow: "Browser", title: "Birthday shopping for Maya", body: "Bakery menu and gift ideas", src: "Sample snapshot" },
    ],
  },
  {
    id: "tasks",
    label: "Tasks",
    note: "Requests and commitments I found in email and messages on your screen.",
    rows: [{ eyebrow: "Task", title: "Send the build by Friday", body: "Mark it done, snooze it, or say it isn't yours. Task reminders wait while I'm paused.", src: "Sample task" }],
  },
  {
    id: "cloud",
    label: "Cloud",
    note: "I need both of these to bring a memory back.",
    rows: [
      { eyebrow: "Cloud", title: "Your model and Supermemory", body: "Your AI model gets cleaned text from your screen. Supermemory gets the memories made from it. Without both keys I only save activity on this device, and no notes appear.", src: "" },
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
          <b>Local memories</b>, <b>Snapshots</b>, <b>Tasks</b> and the <b>Cloud</b> settings.
        </p>
        <p>Right-click for Open, Pause or Resume capture, Settings and Quit.</p>
        <button className="obtn big" onClick={() => { const v = !paused; setPaused(v); window.dispatchEvent(new CustomEvent(v ? "nimbus:sleepy" : "nimbus:wake")); }} aria-pressed={paused}>
          {paused ? "Resume capture" : "See the paused state"}
        </button>
      </div>
    </div>
  );
}

/* Painted Nimbus scroll companion: the ORIGINAL painted art, brought to
   life with body physics — spring travel, hop arcs, squash-and-stretch,
   breathing, landing bounce, cursor excitement. Pose changes crossfade
   mid-hop so there is never a hard pop; the life is in the motion.
   Enhancement only: no-JS / reduced-motion keep the static page. */
const POSES: Record<string, string> = { hero, peek, p1, p2, p3, p4, p5, p6 };
type Mood = "normal" | "happy" | "curious" | "sleepy" | "greet";
const POSE_MOOD: Record<string, Mood> = {
  hero: "greet", p2: "curious", p1: "normal", p3: "curious", p6: "sleepy", peek: "greet",
};
const MOOD_POSE: Record<Mood, string | null> = {
  normal: null, happy: "p4", curious: "p2", sleepy: "p5", greet: null,
};

function Companion() {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const el = ref.current;
    if (!el) return;
    const bodyEl = el.querySelector<HTMLElement>(".cmp-body")!;
    const imgA = el.querySelector<HTMLImageElement>(".cmp-a")!;
    const imgB = el.querySelector<HTMLImageElement>(".cmp-b")!;
    const shadow = el.querySelector<HTMLElement>(".cmp-shadow")!;
    const zzz = el.querySelector<HTMLElement>(".cmp-zzz")!;
    // preload poses lazily so they never compete with first paint
    const preload = () => Object.values(POSES).forEach((src, i) =>
      setTimeout(() => { const im = new Image(); im.src = src; }, i * 220));
    if ("requestIdleCallback" in window) requestIdleCallback(preload, { timeout: 3500 });
    else setTimeout(preload, 1800);
    const startTimer = setTimeout(() => document.body.classList.add("companion-on"), 650);

    // crossfading pose layers
    let front = imgA, back = imgB, curPose = "";
    const setPose = (pose: string) => {
      if (pose === curPose || !POSES[pose]) return;
      curPose = pose;
      back.src = POSES[pose];
      back.style.opacity = "1";
      front.style.opacity = "0";
      [front, back] = [back, front];
    };

    type Key = { s: number; x: number; y: number; w: number; pose: string; docTop: number };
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
        return { s, x: r.left, y: docTop - s, w: window.innerWidth <= 700 ? Math.min(r.width, 68) : r.width, pose: a.dataset.pose || "p1", docTop };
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
      if (sy <= ks[0].s) return { x: ks[0].x, y: ks[0].y, w: ks[0].w, pose: ks[0].pose, hop: 0, t: 0 };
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
            pose: t < 0.45 ? a.pose : b.pose,
            hop: Math.sin(Math.PI * t) * Math.min(72, 20 + dist * 0.18),
            t,
          };
        }
      }
      const last = ks[ks.length - 1];
      return { x: last.x, y: last.y, w: last.w, pose: last.pose, hop: 0, t: 1 };
    };

    let pos: { x: number; y: number; w: number } | null = null;
    let vel = { x: 0, y: 0, w: 0 };
    let mood: Mood = "greet";
    let moodUntil = performance.now() + 2800;
    let anchorMood: Mood = "greet";
    let pointer: { x: number; y: number } | null = null;
    let raf = 0;
    let last = performance.now();
    let wasTravelling = false;
    let landAt = 0; // landing squash start
    let landPower = 0;
    let shuffleAt = performance.now() + 5000;
    let shuffleStart = 0;
    let exciteAt = 0;
    let greetStart = performance.now();
    const setMood = (m: Mood, ms: number) => {
      mood = m; moodUntil = performance.now() + ms;
      if (m === "greet") greetStart = performance.now();
    };
    const onCopy = () => setMood("happy", 3000);
    const onCurious = () => setMood("curious", 2600);
    const onSleepy = () => setMood("sleepy", 6500);
    const onWake = () => setMood("greet", 2000);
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
      const rawDt = (now - last) / 1000;
      if (rawDt < 0.032 && !wasTravelling && mood === "normal") return; // idle at ~30fps
      const dt = Math.min(0.05, rawDt);
      last = now;
      const t = target(window.scrollY);
      const tMood = POSE_MOOD[t.pose] || "normal";
      if (tMood !== anchorMood) {
        anchorMood = tMood;
        if (now > moodUntil) setMood(anchorMood, anchorMood === "greet" ? 2800 : 1400);
      }
      if (now > moodUntil && mood !== anchorMood) mood = anchorMood;
      setPose(MOOD_POSE[mood] || t.pose);
      if (!pos) pos = { x: t.x, y: t.y, w: t.w };
      // soft under-damped spring — smooth follow with a gentle overshoot
      const k = 34, c = 10.2;
      vel.x += ((t.x - pos.x) * k - vel.x * c) * dt;
      vel.y += ((t.y - pos.y) * k - vel.y * c) * dt;
      vel.w += ((t.w - pos.w) * k - vel.w * c) * dt;
      pos.x += vel.x * dt; pos.y += vel.y * dt; pos.w += vel.w * dt;
      const speed = Math.hypot(vel.x, vel.y);
      const travelling = speed > 30 || t.hop > 6;
      if (wasTravelling && !travelling) { landAt = now; landPower = Math.min(1, speed / 300 + 0.45); }
      wasTravelling = travelling;
      const time = now / 1000;
      const sleepy = mood === "sleepy";

      // idle life: breathing, bob, occasional shuffle hop
      const breath = Math.sin(time * (sleepy ? 1.05 : 1.85)) * (sleepy ? 0.02 : 0.013);
      let hopY = -t.hop;
      let squashX = 1 + breath, squashY = 1 - breath;
      const bob = travelling ? 0 : Math.sin(time * 1.85) * 2.4;
      if (!travelling && !sleepy && now > shuffleAt) { shuffleStart = now; shuffleAt = now + 5200 + Math.random() * 5200; }
      const shP = (now - shuffleStart) / 560;
      if (shP >= 0 && shP < 1 && !travelling) {
        hopY -= Math.sin(Math.PI * shP) * 13;
        const sq = Math.sin(Math.PI * shP);
        squashY += sq * 0.07; squashX -= sq * 0.045;
      }
      // travel stretch + landing squash bounce
      if (travelling) {
        const stretch = Math.min(0.15, speed / 2400) + t.hop / 900;
        squashY += stretch; squashX -= stretch * 0.62;
      }
      const landP = (now - landAt) / 620;
      if (landAt && landP < 1) {
        const sq = Math.sin(Math.PI * Math.min(1, landP * 1.6)) * (1 - landP) * 0.16 * landPower;
        squashY -= sq; squashX += sq * 0.8;
        hopY -= Math.max(0, Math.sin(Math.PI * (landP - 0.25) / 0.75)) * 7 * landPower * (landP > 0.25 ? 1 : 0);
      }
      // moods
      let tilt = Math.sin(time * 0.65) * 1.7;
      if (mood === "happy") {
        const b = Math.abs(Math.sin(time * 7.2));
        hopY -= b * 19;
        squashY += (b - 0.5) * 0.15; squashX -= (b - 0.5) * 0.1;
        tilt += Math.sin(time * 7.2) * 4;
      } else if (mood === "curious") {
        tilt += 6 + Math.sin(time * 2.6) * 2.4;
        hopY -= Math.max(0, Math.sin(time * 3.1)) * 4;
      } else if (sleepy) {
        squashY *= 0.94; squashX *= 1.035;
        tilt += 3.2 + Math.sin(time * 1.05) * 0.8;
      } else if (mood === "greet") {
        const gp = (now - greetStart) / 1000;
        if (gp < 2.4) tilt += Math.sin(gp * 8.5) * 6.5 * Math.exp(-gp * 1.15);
        hopY -= Math.max(0, Math.sin(gp * 6.2)) * 8 * Math.exp(-gp * 1.3);
      }
      // cursor proximity: lean toward it, excited hop when close (desktop)
      let lean = Math.max(-12, Math.min(12, vel.x * 0.02));
      if (pointer && window.innerWidth > 700 && !sleepy) {
        const cx = pos.x + pos.w / 2, cy = pos.y + pos.w * 0.45;
        const dx = pointer.x - cx, dy = pointer.y - cy;
        const d = Math.hypot(dx, dy);
        if (d < 340) {
          lean += Math.max(-7, Math.min(7, dx / 42)) * (1 - d / 340);
          tilt += Math.max(-4, Math.min(4, dx / 70)) * (1 - d / 340);
          if (d < 150 && now - exciteAt > 2600 && !travelling) {
            exciteAt = now; shuffleStart = now;
          }
        }
      }
      const lift = Math.max(0, -hopY);
      el.style.transform =
        `translate3d(${pos.x}px, ${pos.y + bob + hopY}px, 0) rotate(${lean}deg) scale(${pos.w / 130})`;
      el.style.opacity = "1";
      bodyEl.style.transform = `rotate(${tilt}deg) scale(${squashX}, ${squashY})`;
      const shScale = Math.max(0.45, 1 - lift / 130);
      shadow.style.transform =
        `translate(-50%, 0) scale(${shScale}, 1)`;
      shadow.style.opacity = String(0.34 * shScale + 0.05);
      zzz.style.opacity = sleepy ? String(0.5 + Math.sin(time * 1.5) * 0.4) : "0";
      zzz.style.transform = `translateY(${Math.sin(time * 1.5) * -4}px) rotate(6deg)`;
    };
    const rafTimer = setTimeout(() => { raf = requestAnimationFrame(frame); }, 650);
    return () => {
      clearTimeout(startTimer); clearTimeout(rafTimer);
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
      <div className="cmp-shadow" />
      <div className="cmp-body">
        <img className="cmp-img cmp-a" src={hero} alt="" draggable={false} fetchPriority="low" decoding="async" />
        <img className="cmp-img cmp-b" src={hero} alt="" draggable={false} fetchPriority="low" decoding="async" style={{ opacity: 0 }} />
      </div>
      <span className="cmp-zzz">z z</span>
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
            <p className="hero-note">You'll need your own AI model key and a Supermemory key. There's no installer yet, so for now the code lives on GitHub.</p>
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
            When what you're writing matches something I remember, a note appears. When it doesn't, I stay quiet. Try
            these three sample scenes and see the difference.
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
                remembering: projects, decisions, preferences, plans and references. The original text stays on your device. Your AI model gets a cleaned copy, and Supermemory gets the memories made from it.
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
                screen, and tasks. I only hand you the words. What you paste, and where, is always up to you.
              </p>
              <div className="mini-tabs" aria-hidden="true">
                <span className="on">Local memories</span>
                <span>Snapshots</span>
                <span>Tasks</span>
                <span>Cloud</span>
              </div>
            </article>
          </div>
        </section>

        <section className="wrap section" id="whats-new">
          <span className="lbl sec-lbl">What's new</span>
          <h2>
            Lighter in the tray, <em>better</em> at remembering
          </h2>
          <div className="steps">
            <article className="step">
              <span className="lbl">Always on</span>
              <h3>Lighter while it waits</h3>
              <p>
                My windows are built when you open them and released when you close them (the popup stays ready after its first card), and I check less often when you're away.
                On a Linux test machine, idle memory fell from about 337 MB to about 54 MB before any window was opened, and settled around 161 MB after a window had been opened and closed.
              </p>
            </article>
            <article className="step">
              <span className="lbl">Memory</span>
              <h3>Memories with evidence</h3>
              <p>
                Your AI model turns activity into facts and tasks, and each one has to quote what was on your screen.
                Supermemory searches by meaning, so I can bring back a related memory even when it shares no words with your screen.
              </p>
            </article>
            <article className="step">
              <span className="lbl">Recommendations</span>
              <h3>One note, picked with care</h3>
              <p>
                I weigh the match, how recent it is, unfinished work, coming back to a task, and what you copied or dismissed.
                Finished tasks and memories you keep dismissing stay quiet. And when you open a related app, window or page,
                I can bring up a heads-up before you start typing.
              </p>
            </article>
          </div>
          <p className="sec-lede">And in the app, I'm now the same painted Nimbus you see here.</p>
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
            Know what <em>leaves your computer</em>
          </h2>
          <div className="privacy-card">
            <ul className="facts">
              <li>The original text I capture stays on your computer and is deleted after 90 days. So are its memories in Supermemory, while your key is saved. Tasks stay in your list.</li>
              <li>On Windows, saved keys and captured content are protected with user-scoped DPAPI.</li>
              <li>Once you save a model key and start capture, cleaned text from your screen goes to that model. With a Supermemory key, the memories made from it go to Supermemory. Screenshots are never sent.</li>
              <li>Pause stops capture, AI processing, uploads and reminders until you resume.</li>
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
              <p>Windows. Second Memory lives in the Windows tray. It reads Chrome and Edge pages without an extension.</p>
            </details>
            <details>
              <summary>Do I need API keys?</summary>
              <p>
                Yes, two: one for an AI model (OpenRouter, OpenCode Zen, Gemini or any OpenAI-compatible service) and one for
                Supermemory. Without them I can save activity on your device, but I can't bring anything back. Your providers may charge you.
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
                Pausing stops me from noticing anything new, cancels background AI work, and holds uploads and reminders until you resume. It can't
                pull back requests that were already sent. What I've saved stays, but activity older than 90 days is still deleted.
              </p>
            </details>
            <details>
              <summary>How do I stop it from seeing certain apps?</summary>
              <p>
                Add them to the denylist in Settings. From then on I skip those apps, though anything I already saved from them stays
                until it is 90 days old.
              </p>
            </details>
            <details>
              <summary>What is the browser companion?</summary>
              <p>
                An optional extension. Chrome and Edge work without it. It passes the text of the focused page to the app and skips
                hidden and editable elements. The README explains how to load it unpacked and register the native host.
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
