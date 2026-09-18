# Second Memory

Windows tray widget that captures visible app/browser context, stores it in Supermemory, and surfaces quiet recommendations plus reminders.

## Run

1. Install Rust (stable MSVC) and Node 20+.
2. Copy your OpenCode Zen and Supermemory API keys into the onboarding screen (optional Gemini fallback).
3. `npm install`
4. `npm run tauri dev`

Consent once. Capture is global after that. Pause from the widget. Optional denylist is optional.

## Browser companion

Load `extension/` unpacked in Chrome or Edge. Point `extension/com.secondmemory.host.json` `path` at `secondmemory-native-host.exe` and `allowed_origins` at the unpacked extension ID, then register:

```
reg add "HKCU\Software\Google\Chrome\NativeMessagingHosts\com.secondmemory.host" /ve /t REG_SZ /d "C:\full\path\com.secondmemory.host.json" /f
reg add "HKCU\Software\Microsoft\Edge\NativeMessagingHosts\com.secondmemory.host" /ve /t REG_SZ /d "C:\full\path\com.secondmemory.host.json" /f
```

The host posts page context to `127.0.0.1:17331`. Input values are never collected.

## Tests

Use an MSVC + Windows SDK environment (`src-tauri/run-tests.bat` sets `LIB` for `kernel32.lib` / `dbghelp.lib`):

```
src-tauri\run-tests.bat
npm run test:extension
```

Free Zen models rotate and may train on prompts. NVIDIA `nemotron-*` ids are excluded. Supermemory Free (~$5/mo) pauses ingestion at the local meter; retrieval continues.
