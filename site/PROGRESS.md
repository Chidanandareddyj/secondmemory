# Landing page progress

- [x] Read README, AGENTS.md, App.css, Popup/Panel/Welcome/TrayMenu, nimbus.ts
- [x] Scaffold site/ (Vite + React + TypeScript, plain CSS), copy fonts + Nimbus art
- [x] Page sections + interactive demo (Cold email / Picnic / Birthday, Copy, Ignore, Try again)
- [x] Build, root build, extension tests
- [x] Screenshots 390/1440 + demo states, visual fix pass, no overflow 360–1920
- [x] Lighthouse: mobile 96 / 100 / 100 / 100, desktop 100 across (QA harness run)
- [x] Push branch, open PR (#2)

Notes
- All 9 bundled TTFs and all Nimbus PNGs are copied into site/src/assets/.
  The page declares only the 5 font faces it uses, as woff2 copies of those
  TTFs (~176 KB total instead of ~510 KB), and loads Nimbus as resized webp
  copies; originals stay in the repo. This is what gets mobile Lighthouse
  performance to 96.
- og:image / twitter:image are root-relative (/og.png) until the deploy
  domain exists. Scrapers need an absolute URL — fix at deploy time.
- Sitemap lists a placeholder Vercel origin; update it with the real domain.
- No release or installer exists, so the page links to GitHub only.
- [x] Nimbus sky background + motion (sky drift, Nimbus float, section reveal)

Notes (sky)
- Page background is the supplied sky-bg.jpg (2880x1400, in
  site/src/assets/), painted on a position:fixed body::before layer
  (z-index:-1) instead of background-attachment:fixed, which iOS Safari
  handles badly. background-size cover, center top, no-repeat;
  auto 100% under 700px. Cream grid remains inside the app panel only.
- CSS references sky-bg.webp, an 8 KB derivative (1920w, q72) of the
  187 KB JPG, which stays in the repo as source. The JPG alone dropped
  mobile Lighthouse performance to ~73 in headless testing.
- Motion: 80s sky drift (transform only), gentle Nimbus float, ticket
  pop-in (existing), section fade/rise via IntersectionObserver once,
  button transitions, Copy check pop. All off under
  prefers-reduced-motion; content visible without JS.
- Lighthouse after sky+motion: mobile ~80-85, desktop 99-100
  (performance; a11y/best-practices/SEO 100). Same-machine baseline
  without sky measured 90 mobile that day (96 when first built), so
  part of the drop is machine variance, part is infinite-animation
  cost in software-rendered headless Chrome.
- [x] Nimbus scroll companion: one fixed Nimbus travels between the
  data-anchor spots (hero, Try-it perch, three steps staggered, panel
  perch, privacy, FAQ perch, footer), pose swaps with a squash pop,
  idle float, travel tilt + arc. Demo/panel mockups keep their internal
  poses. Statics hide only via JS class; reduced-motion/no-JS unchanged.
  Lighthouse: mobile 86, desktop 99 (a11y/best-practices/SEO 100).
- [x] Animated vector Nimbus companion: layered SVG recreation of the
  painted art (cloud body, blue underside, star, glossy eyes, cheeks,
  arms, feet), procedural animation — breathing, blinking, gaze follows
  cursor/wanders, spring travel with hop arcs, squash-and-stretch, lean,
  feet patter, arm swing/wave, expressions (happy bounce + arc eyes on
  demo Copy, curious tilt on suggestion, sleepy droop + Zzz at privacy /
  panel paused, wave at hero/footer). No more image swaps; static
  sections keep the painted PNGs. Reduced-motion/no-JS unchanged.
  Lighthouse: mobile 99, desktop 100 (a11y/best-practices/SEO 100);
  JS 79 KB gzipped. Scroll video recorded for review.

- Painted companion v3: vector recreation removed per user feedback ("not
  closer to the character"). Travelling companion is now the original
  painted Nimbus art with body-physics animation: spring travel, hop arcs,
  squash-and-stretch, landing bounce, breathing, shuffle hops, cursor
  lean/excitement, shadow ellipse, sleepy Zzz; pose changes crossfade
  mid-hop. Build ok, JS ~78 KB gz, QA 24/24. Lighthouse desktop 99-100,
  mobile 75-82 across runs on this machine (LCP-bound, high variance;
  a11y/best-practices/SEO 100).
