# CamPanel

A Tauri 2 + React + TypeScript replacement for the PCPanel Mini's software. See README.md for
features and layout.

## Commands

- `npm run dev`: run with hot reload. Rust changes rebuild and restart the app.
- `npm run typecheck`, `npm test`: run both before saying a change is done.
- `npm run dist`: NSIS installer.
- `npm run icons`: regenerate `src-tauri/icons/` from `icon.svg`.

## Gotchas

- `CAMPANEL_DATA_DIR=<dir>` runs against a separate data folder. Use it for testing; never use the
  real `%APPDATA%\com.camjewell.campanel`. A fresh folder auto-imports from the PCPanel app.
- Only one process can drive the panel. Quit PCPanel (and any other CamPanel) first, or the
  device won't open.
- The UI listens for the `live`/`audio`/`config` events *before* calling `get_initial`, and the
  engine updates the shared snapshot before emitting. Keep both orders, or a connect that happens
  while the window loads gets lost.
- Knob reports in the first 600 ms after connect count as initial positions and don't change
  volumes. Turning applies a ±1 jitter deadband. A hold is 500 ms; button debounce is 40 ms.
- The lighting report is `[6, 2, then 7 bytes per knob: 1, r, g, b, 0, 0, 0]`, and the init
  report is `[1]`.
- Profile auto-switch fires only when focus changes. It ignores CamPanel itself and shell
  processes.
- The overlay window is non-activating and click-through; it must never take focus.
- Volume boost (app knobs up to 200%) lives in `audio.rs`. It raises the default output's dB by
  the gain and divides every app's own volume on that device by the same gain, so other apps
  sound unchanged. The gain is whatever the loudest app needs, capped by the device's max dB.
  When raising, lower the apps before the device, or something blares. Ending a boost restores
  the exact base scalar. A Windows volume change during a boost becomes the new boosted level.
  Changing the default output ends the boost.
- A knob's range comes from `Knob::range(default output)`: a `ranges` entry for that device (ids
  match in any case) or else `min`/`max`. `refresh_sessions` notices the default output change and
  re-applies app and all-except knobs at their positions (`output_changed`); focused-app knobs are
  skipped, since their position belongs to whichever app was focused when they were turned.
- The boost state is saved to `boost.json` in the data dir, so a crash can be undone on the next
  start (`recover_boost`). A clean exit ends the boost through `Msg::Shutdown` from the
  `RunEvent::Exit` handler. Don't bypass that path with `std::process::exit`.
- Design: gunmetal palette. Bahnschrift for numbers and labels, Segoe UI Variable for everything
  else. The accent is the selected knob's color. Avoid all-caps labels and middle-dot meta strings.
