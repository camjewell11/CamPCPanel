# CamPanel

A modern Windows control panel for the **PCPanel Mini** (4 knobs, each with a push button and an
RGB ring). It replaces the stock PCPanel app. It is built with Tauri 2 (Rust) and React.

## What it does

- **Knobs.** Each knob can control one of these:
  - a group of apps
  - whatever app is in the foreground
  - every app except a chosen few
  - the default output
  - the microphone

  You can set a volume range and a response curve, either even or finer at low volume.
- **Volume boost.** App knobs can go past 100%, up to 200%, for apps that are too quiet. CamPanel
  raises the Windows volume and lowers every other app by the same amount, so only the boosted
  app gets louder. Boosted levels show in amber. Windows volume goes back to where it was once
  nothing needs the boost.
- **Per-device ranges.** A knob can have its own range for each output device, such as 0–150% on
  headphones and 0–200% on speakers. When the Windows default output changes, CamPanel re-applies
  each app knob's position with the new device's range.
- **Buttons.** Each button has separate actions for a press and for a half-second hold:
  - mute
  - media keys (play/pause, previous, next, stop)
  - mute the mic
  - cycle the output device, or set a specific one
  - go to the next profile, or to a specific profile
  - launch a program
  - send a key combo
- **Profiles.** A profile can switch in automatically when a chosen app comes to the foreground.
- **Volume overlay.** A small card shows the app and its level while you turn a knob. It never
  takes focus, so games keep running.
- **Mixer.** Every audio session with its own slider, plus the output and input devices.
- **Rings.** Each knob gets a static color, with a global brightness setting.
- **Import.** On first run, CamPanel imports your profiles from the PCPanel app's `save.json`.
- **Tray and startup.** Closing the window hides it to the tray. CamPanel can start with Windows,
  minimized.

## Layout

| Path | What's there |
| --- | --- |
| `src/` | React UI: `App.tsx` (shell), `Deck.tsx` (knob deck), `Editor.tsx`, `Mixer.tsx`, `Settings.tsx`, `Overlay.tsx` |
| `src-tauri/src/main.rs` | Commands, tray, autostart, single instance, overlay window |
| `src-tauri/src/engine.rs` | The engine thread: knobs, buttons, holds, profile auto-switch, events to the UI |
| `src-tauri/src/hid.rs` | The PCPanel Mini USB HID protocol (VID `0483`, PID `A3C4`) |
| `src-tauri/src/audio.rs` | Core Audio sessions and endpoints, and setting the default output |
| `src-tauri/src/config.rs` | Config, profile and knob types, and atomic saves to `config.json` |
| `src-tauri/src/import.rs` | Import from PCPanel's `save.json` |
| `src-tauri/src/winutil.rs`, `input.rs`, `tray.rs` | Win32 helpers, SendInput, the tray menu |

Settings live in `%APPDATA%\com.camjewell.campanel` (`config.json` and `campanel.log`).

## Building

You need Node 20+, Rust stable, and the WebView2 runtime (it ships with Windows 11).

```
npm install
npm run dev        # run with hot reload
npm run typecheck  # TypeScript
npm test           # Rust unit tests
npm run dist       # installer in src-tauri/target/release/bundle/nsis
```

Quit the PCPanel app before running CamPanel. Only one program can drive the panel at a time.
