// Mirrors src-tauri/src/config.rs and engine.rs (serde camelCase).

export type Target =
  | { kind: "none" }
  | { kind: "master"; device?: string | null }
  | { kind: "mic"; device?: string | null }
  | { kind: "apps"; apps: string[] }
  | { kind: "focused" }
  | { kind: "allExcept"; apps: string[] };

export type MediaKey = "playPause" | "next" | "previous" | "stop";

export type Action =
  | { kind: "none" }
  | { kind: "mute" }
  | { kind: "media"; key: MediaKey }
  | { kind: "muteMic" }
  | { kind: "cycleOutput"; devices: string[] }
  | { kind: "setOutput"; device: string }
  | { kind: "nextProfile" }
  | { kind: "profile"; id: string }
  | { kind: "launch"; path: string; args: string }
  | { kind: "keys"; combo: string };

export type Curve = "linear" | "fine";

/** A knob's range while one output device is the Windows default. */
export interface DeviceRange {
  device: string;
  /** The device's name when the range was set, shown while it's unplugged. */
  name: string;
  min: number;
  max: number;
}

export interface Knob {
  label: string;
  color: string;
  target: Target;
  min: number;
  max: number;
  /** Ranges that replace min/max while their device is the default output. */
  ranges: DeviceRange[];
  curve: Curve;
  press: Action;
  hold: Action;
}

export interface Profile {
  id: string;
  name: string;
  knobs: Knob[];
  autoApps: string[];
}

export type OverlayPosition = "bottomCenter" | "topCenter" | "bottomRight" | "topRight";

export interface Settings {
  overlay: boolean;
  overlayPosition: OverlayPosition;
  brightness: number;
  syncNewApps: boolean;
}

export interface Config {
  version: number;
  profiles: Profile[];
  activeProfile: string;
  settings: Settings;
}

export interface KnobLive {
  position: number | null;
  level: number | null;
  muted: boolean;
  pressed: boolean;
}

export interface Live {
  connected: boolean;
  serial: string | null;
  knobs: KnobLive[];
  activeProfile: string;
  focused: string | null;
}

export interface AppView {
  id: string;
  name: string;
  volume: number;
  muted: boolean;
  playing: boolean;
}

export interface Device {
  id: string;
  name: string;
  isDefault: boolean;
}

export interface AppInfo {
  name: string;
  path: string;
}

export interface AudioSnapshot {
  apps: AppView[];
  outputs: Device[];
  inputs: Device[];
  known: Record<string, AppInfo>;
  outputLevel: [number, boolean] | null;
  inputLevel: [number, boolean] | null;
}

export interface Snapshot {
  live: Live;
  audio: AudioSnapshot;
}

export interface Initial {
  config: Config;
  snapshot: Snapshot;
  pcpanelFound: boolean;
  pcpanelRunning: boolean;
}

export interface WindowApp {
  id: string;
  name: string;
  path: string;
}

export interface OverlayInfo {
  title: string;
  detail: string;
  glyph: "output" | "mic" | "app" | "apps" | "focused" | "except" | "profile" | "none";
  app: string | null;
  level: number | null;
  muted: boolean;
  /** The knob asked for more than the apps could get: the boost is out of room on this device. */
  capped: boolean;
  color: string;
}

export const SYSTEM_SOUNDS = "#system";
