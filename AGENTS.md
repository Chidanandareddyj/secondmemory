# Second Memory — agent notes

Windows tray app (Tauri 2 + React/TypeScript, Rust backend, Chrome/Edge extension).
Captures visible foreground/browser text locally, groups it into memories, and
surfaces one recall card (popup) plus a panel. Nimbus paper UI: cream grid
paper, cobalt accent, Nimbus character. Keep that design; do not redesign
without the owner's approval.

## Map
- `src/views/` — Panel, Popup, TrayMenu, Welcome. `src/App.css` — all styles,
  bundled paper fonts in `src/assets/fonts/` (no network fonts).
- `src-tauri/src/ui.rs` — tray, popup, and panel windows.
- `src-tauri/src/lib.rs` — Tauri commands and app wiring. Window close hides
  to the tray; never prevent exit (sign-out/shutdown must exit).
- Backend modules: pipeline, intelligence, memory, storage (SQLite schema —
  do not change migrations casually), supermemory, models.

## Checks (run before pushing)
- `npm run build`
- `npm run test:extension`
- `cargo check`, `cargo clippy`, `cargo test` in `src-tauri/`
- `cargo check --target x86_64-pc-windows-gnu` in `src-tauri/` — Windows-only
  code (UIA, OCR, tray) does not compile-check on Linux without this.
  Clippy `--fix` on Linux once removed a Windows-only import; re-check the
  Windows target after any automated fix.

## Rules
- Keep clippy at zero warnings. Dead code gets `#[cfg(test)]`, a cfg gate, or
  an `#[allow(dead_code)]` with a one-line reason — never silence silently.
- Destructive actions (graph delete, forget) always ask for confirmation.
- The popup must not steal focus: `SW_SHOWNOACTIVATE` on Windows.
- Work on a branch, PR in the owner's name, no merge without his approval.
