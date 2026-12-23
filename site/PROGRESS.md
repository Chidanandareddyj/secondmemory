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
