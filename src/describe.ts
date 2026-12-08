import { appName } from "./api";
import type { Action, AppInfo, Device, Knob, Profile, Target } from "./types";

export function appList(apps: string[], known: Record<string, AppInfo>): string {
  if (apps.length === 0) return "No apps chosen";
  const names = apps.map((a) => appName(a, known));
  if (names.length <= 2) return names.join(" + ");
  return `${names[0]} + ${names.length - 1} more`;
}

export function targetTitle(t: Target, known: Record<string, AppInfo>, focused: string | null): string {
  switch (t.kind) {
    case "none":
      return "Not assigned";
    case "master":
      return "Volume";
    case "mic":
      return "Microphone";
    case "apps":
      return t.apps.length ? appList(t.apps, known) : "Choose apps";
    case "focused":
      return focused ? appName(focused, known) : "Focused app";
    case "allExcept":
      return t.apps.length ? "Everything else" : "All apps";
  }
}

export function targetDetail(t: Target, known: Record<string, AppInfo>, outputs: Device[], inputs: Device[]): string {
  const dev = (list: Device[], id?: string | null) =>
    id ? list.find((d) => d.id === id)?.name ?? "Disconnected device" : "Default device";
  switch (t.kind) {
    case "none":
      return "Turning does nothing";
    case "master":
      return dev(outputs, t.device);
    case "mic":
      return dev(inputs, t.device);
    case "apps":
      return t.apps.length > 1 ? `${t.apps.length} apps together` : "App volume";
    case "focused":
      return "Whatever app is in front";
    case "allExcept":
      return t.apps.length ? `except ${appList(t.apps, known)}` : "Every app with sound";
  }
}

export function knobTitle(k: Knob, known: Record<string, AppInfo>, focused: string | null) {
  if (k.label.trim() && k.target.kind !== "focused") return k.label.trim();
  return targetTitle(k.target, known, focused);
}

export function targetGlyph(t: Target): string {
  switch (t.kind) {
    case "master":
      return "output";
    case "mic":
      return "mic";
    case "apps":
      return t.apps.length > 1 ? "apps" : "app";
    case "focused":
      return "focused";
    case "allExcept":
      return "except";
    default:
      return "none";
  }
}

const mediaNames = { playPause: "Play / pause", next: "Next track", previous: "Previous track", stop: "Stop" };

export function actionSummary(a: Action, profiles: Profile[], outputs: Device[]): string {
  switch (a.kind) {
    case "none":
      return "Nothing";
    case "mute":
      return "Mute";
    case "media":
      return mediaNames[a.key];
    case "muteMic":
      return "Mute mic";
    case "cycleOutput":
      return "Next output";
    case "setOutput":
      return outputs.find((d) => d.id === a.device)?.name ?? "Switch output";
    case "nextProfile":
      return "Next profile";
    case "profile":
      return profiles.find((p) => p.id === a.id)?.name ?? "Switch profile";
    case "launch":
      return a.path ? `Open ${a.path.split(/[\\/]/).pop()}` : "Open…";
    case "keys":
      return a.combo || "Shortcut";
  }
}

/** The top of a knob's range in percent: apps can be boosted to 200%, devices stop at 100%. Matches `Target::max_level`. */
export function maxLevel(t: Target): number {
  return t.kind === "apps" || t.kind === "focused" || t.kind === "allExcept" ? 200 : 100;
}

/** How much a level past 100% raises the sound, as "+4.1 dB". */
export function boostDb(level: number): string {
  return `+${(20 * Math.log10(level / 100)).toFixed(1)} dB`;
}
