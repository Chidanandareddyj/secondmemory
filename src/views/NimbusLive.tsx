import { useEffect, useRef } from "react";
import { nimbus } from "../nimbus";

/**
 * Painted Nimbus, the same original art and body physics as the website
 * companion (spring settle, landing squash, breathing, shuffle hops, moods).
 * Only transform and opacity change. The frame loop runs only while something
 * is moving or a mood is playing, drops to about 30 fps while idling, and stops
 * completely when the window is hidden or the user prefers reduced motion.
 */
export type NimbusMood = "greet" | "normal" | "curious" | "happy" | "sleepy";
type Pose = keyof typeof nimbus;

const MOOD_POSE: Partial<Record<NimbusMood, Pose>> = {
  happy: "p4",
  curious: "p2",
  sleepy: "p5",
};

export function NimbusLive({
  pose = "p1",
  mood = "normal",
  className = "",
  shadow = true,
}: {
  pose?: Pose;
  mood?: NimbusMood;
  className?: string;
  shadow?: boolean;
}) {
  const root = useRef<HTMLSpanElement>(null);
  const moodRef = useRef(mood);
  const poseRef = useRef(pose);
  const wake = useRef<() => void>(() => {});
  moodRef.current = mood;
  poseRef.current = pose;

  useEffect(() => {
    const el = root.current;
    if (!el) return;
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)");
    const body = el.querySelector<HTMLElement>(".nl-body")!;
    const imgA = el.querySelector<HTMLImageElement>(".nl-a")!;
    const imgB = el.querySelector<HTMLImageElement>(".nl-b")!;
    const shade = el.querySelector<HTMLElement>(".nl-shadow");
    const zzz = el.querySelector<HTMLElement>(".nl-zzz")!;

    let front = imgA;
    let back = imgB;
    let cur = "";
    const setPose = (p: Pose) => {
      if (p === cur) return;
      cur = p;
      back.src = nimbus[p];
      back.style.opacity = "1";
      front.style.opacity = "0";
      [front, back] = [back, front];
    };
    const still = () => {
      setPose(MOOD_POSE[moodRef.current] || poseRef.current);
      body.style.transform = "";
      el.style.transform = "";
    };
    if (reduced.matches) {
      still();
      return;
    }

    let raf = 0;
    let last = performance.now();
    let shownAt = performance.now();
    let moodSeen: NimbusMood = moodRef.current;
    let moodStart = performance.now();
    let shuffleAt = performance.now() + 3800;
    let shuffleStart = -1e9;
    let settleStart = performance.now();
    let pointer: { x: number; y: number } | null = null;
    let exciteAt = 0;

    const frame = (now: number) => {
      raf = 0;
      if (document.hidden) return;
      const m = moodRef.current;
      if (m !== moodSeen) {
        moodSeen = m;
        moodStart = now;
      }
      const rawDt = (now - last) / 1000;
      const idle = m === "normal" && now - settleStart > 1400;
      if (rawDt < 0.03 && idle) {
        raf = requestAnimationFrame(frame);
        return;
      }
      last = now;
      setPose(MOOD_POSE[m] || poseRef.current);
      const time = now / 1000;
      const sleepy = m === "sleepy";

      // entrance: drop in with a landing squash and a small bounce
      const ep = Math.min(1, (now - settleStart) / 900);
      const enter = 1 - ep;
      let hopY = -enter * enter * 26;
      const breath = Math.sin(time * (sleepy ? 1.05 : 1.85)) * (sleepy ? 0.02 : 0.013);
      let sx = 1 + breath;
      let sy = 1 - breath;
      hopY -= Math.sin(time * 1.85) * 2.2;
      const landP = (now - settleStart - 520) / 620;
      if (landP >= 0 && landP < 1) {
        const sq = Math.sin(Math.PI * Math.min(1, landP * 1.6)) * (1 - landP) * 0.16;
        sy -= sq;
        sx += sq * 0.8;
        hopY -= Math.max(0, Math.sin((Math.PI * (landP - 0.25)) / 0.75)) * 6 * (landP > 0.25 ? 1 : 0);
      }
      // occasional shuffle hop, the quirk
      if (!sleepy && now > shuffleAt) {
        shuffleStart = now;
        shuffleAt = now + 4600 + Math.random() * 4800;
      }
      const shP = (now - shuffleStart) / 560;
      if (shP >= 0 && shP < 1 && !sleepy) {
        const sq = Math.sin(Math.PI * shP);
        hopY -= sq * 12;
        sy += sq * 0.07;
        sx -= sq * 0.045;
      }
      let tilt = Math.sin(time * 0.65) * 1.7;
      const mp = (now - moodStart) / 1000;
      if (m === "happy") {
        const b = Math.abs(Math.sin(time * 7.2));
        hopY -= b * 14;
        sy += (b - 0.5) * 0.15;
        sx -= (b - 0.5) * 0.1;
        tilt += Math.sin(time * 7.2) * 4;
      } else if (m === "curious") {
        tilt += 6 + Math.sin(time * 2.6) * 2.4;
        hopY -= Math.max(0, Math.sin(time * 3.1)) * 4;
      } else if (sleepy) {
        sy *= 0.94;
        sx *= 1.035;
        tilt += 3.2 + Math.sin(time * 1.05) * 0.8;
      } else if (m === "greet" || now - shownAt < 2400) {
        const gp = m === "greet" ? mp : (now - shownAt) / 1000;
        if (gp < 2.4) tilt += Math.sin(gp * 8.5) * 6.5 * Math.exp(-gp * 1.15);
        hopY -= Math.max(0, Math.sin(gp * 6.2)) * 7 * Math.exp(-gp * 1.3);
      }
      // lean toward the pointer when it is close
      let lean = 0;
      if (pointer && !sleepy) {
        const r = el.getBoundingClientRect();
        const dx = pointer.x - (r.left + r.width / 2);
        const d = Math.hypot(dx, pointer.y - (r.top + r.height / 2));
        if (d < 260) {
          lean = Math.max(-7, Math.min(7, dx / 36)) * (1 - d / 260);
          tilt += Math.max(-4, Math.min(4, dx / 64)) * (1 - d / 260);
          if (d < 110 && now - exciteAt > 2600) {
            exciteAt = now;
            shuffleStart = now;
          }
        }
      }
      el.style.transform = "translate3d(0," + hopY.toFixed(2) + "px,0) rotate(" + lean.toFixed(2) + "deg)";
      body.style.transform = "rotate(" + tilt.toFixed(2) + "deg) scale(" + sx.toFixed(3) + "," + sy.toFixed(3) + ")";
      if (shade) {
        const lift = Math.max(0, -hopY);
        const sc = Math.max(0.5, 1 - lift / 110);
        shade.style.transform = "translate(-50%,0) scale(" + sc.toFixed(3) + ",1)";
        shade.style.opacity = (0.32 * sc + 0.05).toFixed(3);
      }
      zzz.style.opacity = sleepy ? (0.5 + Math.sin(time * 1.5) * 0.4).toFixed(2) : "0";
      zzz.style.transform = "translateY(" + (Math.sin(time * 1.5) * -4).toFixed(1) + "px) rotate(6deg)";
      raf = requestAnimationFrame(frame);
    };
    const start = () => {
      if (!raf && !document.hidden && !reduced.matches) {
        last = performance.now();
        raf = requestAnimationFrame(frame);
      }
    };
    wake.current = () => {
      settleStart = performance.now();
      shownAt = settleStart;
      start();
    };
    const onVis = () => {
      if (document.hidden) {
        cancelAnimationFrame(raf);
        raf = 0;
      } else {
        wake.current();
      }
    };
    const onPointer = (e: PointerEvent) => {
      pointer = { x: e.clientX, y: e.clientY };
    };
    const onReduce = () => {
      if (reduced.matches) {
        cancelAnimationFrame(raf);
        raf = 0;
        still();
      } else start();
    };
    document.addEventListener("visibilitychange", onVis);
    window.addEventListener("pointermove", onPointer, { passive: true });
    reduced.addEventListener("change", onReduce);
    start();
    return () => {
      cancelAnimationFrame(raf);
      document.removeEventListener("visibilitychange", onVis);
      window.removeEventListener("pointermove", onPointer);
      reduced.removeEventListener("change", onReduce);
    };
  }, []);

  // A mood or pose change while the loop is stopped (e.g. reduced motion) still swaps the art.
  useEffect(() => {
    wake.current();
    const el = root.current;
    if (el && window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      const img = el.querySelector<HTMLImageElement>(".nl-a")!;
      img.src = nimbus[MOOD_POSE[mood] || pose];
      img.style.opacity = "1";
    }
  }, [mood, pose]);

  return (
    <span ref={root} className={"nl " + className} aria-hidden="true" data-mood={mood}>
      {shadow && <span className="nl-shadow" />}
      <span className="nl-body">
        <img className="nl-img nl-a" src={nimbus[pose]} alt="" draggable={false} />
        <img className="nl-img nl-b" src={nimbus[pose]} alt="" draggable={false} style={{ opacity: 0 }} />
      </span>
      <span className="nl-zzz">z z</span>
    </span>
  );
}
