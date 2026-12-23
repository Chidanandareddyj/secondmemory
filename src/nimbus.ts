import hero from "./assets/nimbus/nimbus-hero-cut.png";
import p1 from "./assets/nimbus/nimbus-p1.png";
import p2 from "./assets/nimbus/nimbus-p2.png";
import p3 from "./assets/nimbus/nimbus-p3.png";
import p4 from "./assets/nimbus/nimbus-p4.png";
import p5 from "./assets/nimbus/nimbus-p5.png";
import p6 from "./assets/nimbus/nimbus-p6.png";
import peek from "./assets/nimbus/nimbus-peek.png";

export const nimbus = { hero, p1, p2, p3, p4, p5, p6, peek };

declare global {
  interface Window {
    __NIMBUS_VIEW?: string;
  }
}

export const viewFromLocation = () => {
  if (window.__NIMBUS_VIEW) return window.__NIMBUS_VIEW;
  const params = new URLSearchParams(window.location.search);
  const q = params.get("view");
  if (q) return q;
  const hash = window.location.hash.replace(/^#/, "");
  return hash || "panel";
};
