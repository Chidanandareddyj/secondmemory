import { useEffect, useState } from "react";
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
        <button className="obtn big" onClick={() => setPaused((v) => !v)} aria-pressed={paused}>
          {paused ? "Resume capture" : "See the paused state"}
        </button>
      </div>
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
              The project you were halfway through, the decision you made last week, the small preference you mentioned
              once. I stay in your Windows tray, notice what you work on, and bring the right detail back under your
              cursor the moment you're writing about it again.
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
            <img className="hero-nimbus" fetchPriority="high" src={hero} alt="" width="190" height="168" />
            <Tray />
          </div>
        </section>

        <section className="wrap section" id="try-it">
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
              <img src={p1} alt="" width="110" height="109" />
              <span className="lbl">Step one</span>
              <h3>I pay attention from the tray</h3>
              <p>
                Once you turn it on, I read the text that's visible in the window you're using, and I keep what's worth
                remembering: projects, decisions, preferences, plans and references. It stays on your device unless you turn on the optional cloud features.
              </p>
              <Tray />
            </article>
            <article className="step">
              <img src={p3} alt="" width="124" height="109" />
              <span className="lbl">Step two</span>
              <h3>The note shows up where you're writing</h3>
              <p>
                When the screen in front of you matches something I kept, a small note appears just under your cursor, with one
                line and a Copy button. If the match is weak, nothing appears, so I'm never in your way.
              </p>
              <Ticket small title="Maya" sub="Maya prefers dark chocolate and almond cake for birthdays." />
            </article>
            <article className="step">
              <img src={p2} alt="" width="110" height="109" />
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
            <img className="privacy-nimbus" src={p6} alt="" width="130" height="124" />
          </div>
        </section>

        <section className="wrap section" id="faq">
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

      <footer className="footer">
        <img src={peek} alt="" width="110" height="94" />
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
