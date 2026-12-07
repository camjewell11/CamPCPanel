import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import type { AppInfo, Config, Initial, WindowApp } from "./types";
import { SYSTEM_SOUNDS } from "./types";

export const api = {
  initial: () => invoke<Initial>("get_initial"),
  saveConfig: (config: Config) => invoke<Config>("save_config", { config }),
  selectProfile: (id: string) => invoke<void>("select_profile", { id }),
  setAppVolume: (app: string, volume: number) => invoke<void>("set_app_volume", { app, volume }),
  setAppMute: (app: string, mute: boolean) => invoke<void>("set_app_mute", { app, mute }),
  setDeviceVolume: (input: boolean, id: string, volume: number) => invoke<void>("set_device_volume", { input, id, volume }),
  setDeviceMute: (input: boolean, id: string, mute: boolean) => invoke<void>("set_device_mute", { input, id, mute }),
  setDefaultOutput: (id: string) => invoke<void>("set_default_output", { id }),
  previewOverlay: () => invoke<void>("preview_overlay"),
  windowApps: () => invoke<WindowApp[]>("window_apps"),
  importPcpanel: (replace: boolean) => invoke<Config>("import_pcpanel", { replace }),
  getAutostart: () => invoke<boolean>("get_autostart"),
  setAutostart: (on: boolean) => invoke<boolean>("set_autostart", { on }),
  openDataDir: () => invoke<void>("open_data_dir"),
};

export function useEvent<T>(name: string, handler: (payload: T) => void) {
  useEffect(() => {
    let off: (() => void) | undefined;
    let dead = false;
    listen<T>(name, (e) => handler(e.payload)).then((f) => (dead ? f() : (off = f)));
    return () => {
      dead = true;
      off?.();
    };
    // The handler is expected to be stable (setState-based).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [name]);
}

const icons = new Map<string, Promise<string | null>>();

export function appIcon(app: string, path?: string): Promise<string | null> {
  if (app === SYSTEM_SOUNDS) return Promise.resolve(null);
  let p = icons.get(app);
  if (!p) {
    p = invoke<string | null>("app_icon", { app, path: path ?? null }).catch(() => null);
    icons.set(app, p);
    // Don't cache a miss forever: the app may be seen with a path later.
    p.then((v) => v === null && icons.delete(app));
  }
  return p;
}

export function useAppIcon(app: string | null | undefined, path?: string) {
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    setSrc(null);
    if (app) appIcon(app, path).then((s) => live && setSrc(s));
    return () => {
      live = false;
    };
  }, [app, path]);
  return src;
}

export function prettyApp(id: string): string {
  if (id === SYSTEM_SOUNDS) return "System sounds";
  const stem = id.replace(/\.exe$/i, "");
  return stem
    .split(/[\s_-]+/)
    .filter(Boolean)
    .map((w) => w[0].toUpperCase() + w.slice(1))
    .join(" ");
}

export function appName(id: string, known: Record<string, AppInfo>): string {
  return known[id]?.name ?? prettyApp(id);
}
