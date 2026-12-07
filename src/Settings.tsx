import { useEffect, useState, type ReactNode } from "react";
import { api } from "./api";
import { Glyph } from "./icons";
import type { Config, OverlayPosition, Settings as S } from "./types";

function Toggle({ on, onChange, label }: { on: boolean; onChange: (v: boolean) => void; label: string }) {
  return <button role="switch" aria-checked={on} aria-label={label} className={`toggle${on ? " on" : ""}`} onClick={() => onChange(!on)} />;
}

function Row({ title, detail, children }: { title: string; detail?: ReactNode; children: ReactNode }) {
  return (
    <div className="setting">
      <div className="setting-text">
        <span className="setting-title">{title}</span>
        {detail && <span className="setting-detail">{detail}</span>}
      </div>
      <div className="setting-control">{children}</div>
    </div>
  );
}

interface Props {
  config: Config;
  onSettings: (s: S) => void;
  onReplaceConfig: (c: Config) => void;
  pcpanelFound: boolean;
  pcpanelRunning: boolean;
}

export function Settings({ config, onSettings, onReplaceConfig, pcpanelFound, pcpanelRunning }: Props) {
  const s = config.settings;
  const set = (patch: Partial<S>) => onSettings({ ...s, ...patch });
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  useEffect(() => {
    api.getAutostart().then(setAutostart).catch(() => setAutostart(false));
  }, []);

  const importProfiles = async () => {
    try {
      const c = await api.importPcpanel(false);
      onReplaceConfig(c);
      setMessage("Added your PCPanel profiles. They're at the end of the profile list.");
    } catch (e) {
      setMessage(String(e));
    }
  };

  return (
    <div className="settings">
      {pcpanelRunning && (
        <div className="banner">
          <Glyph name="bolt" size={18} />
          <span>The PCPanel app is running, so both apps react to the knobs. Quit it from its tray icon, and turn off its “start with Windows” option.</span>
        </div>
      )}

      <h2>Startup</h2>
      <Row title="Start with Windows" detail="Opens quietly in the tray when you sign in.">
        <Toggle label="Start with Windows" on={!!autostart} onChange={async (v) => setAutostart(await api.setAutostart(v).catch(() => !v))} />
      </Row>

      <h2>Volume overlay</h2>
      <Row title="Show the overlay while turning a knob" detail="A small card with the app and its level. It never takes focus, so games keep running.">
        <Toggle label="Show the overlay" on={s.overlay} onChange={(overlay) => set({ overlay })} />
      </Row>
      <Row title="Position">
        <select value={s.overlayPosition} onChange={(e) => set({ overlayPosition: e.target.value as OverlayPosition })}>
          <option value="bottomCenter">Bottom center</option>
          <option value="topCenter">Top center</option>
          <option value="bottomRight">Bottom right</option>
          <option value="topRight">Top right</option>
        </select>
        <button className="ghost" onClick={() => api.previewOverlay()}>
          Show it
        </button>
      </Row>

      <h2>Knobs and lights</h2>
      <Row title={`Ring brightness ${s.brightness}%`}>
        <input className="brightness" type="range" min={0} max={100} value={s.brightness} onChange={(e) => set({ brightness: +e.target.value })} aria-label="Ring brightness" />
      </Row>
      <Row
        title="Match new apps to their knob"
        detail="When an app on a knob starts playing, set it to where the knob is turned. Otherwise it keeps its own volume until you turn the knob."
      >
        <Toggle label="Match new apps to their knob" on={s.syncNewApps} onChange={(syncNewApps) => set({ syncNewApps })} />
      </Row>

      <h2>Your data</h2>
      <Row title="Import from the PCPanel app" detail={pcpanelFound ? "Adds its profiles, knob assignments, and colors as new profiles." : "PCPanel's save file wasn't found on this PC."}>
        <button className="ghost" disabled={!pcpanelFound} onClick={importProfiles}>
          Import profiles
        </button>
      </Row>
      <Row title="Settings folder" detail="config.json holds your profiles; campanel.log helps when something misbehaves.">
        <button className="ghost" onClick={() => api.openDataDir()}>
          <Glyph name="folder" size={16} /> Open folder
        </button>
      </Row>
      {message && <p className="note">{message}</p>}
    </div>
  );
}
