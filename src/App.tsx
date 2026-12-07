import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useRef, useState, type CSSProperties } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "./api";
import { Deck } from "./Deck";
import { knobTitle } from "./describe";
import { AppChips, KnobEditor } from "./Editor";
import { Glyph } from "./icons";
import { Mixer } from "./Mixer";
import { Settings } from "./Settings";
import type { AudioSnapshot, Config, Initial, Knob, Live, Profile } from "./types";

type View = "knobs" | "mixer" | "settings";

const emptyAudio: AudioSnapshot = { apps: [], outputs: [], inputs: [], known: {}, outputLevel: null, inputLevel: null };

function newId() {
  return `profile-${Math.random().toString(36).slice(2, 8)}`;
}

function ProfileBar({ profile, profiles, audio, onChange, onDuplicate, onDelete }: { profile: Profile; profiles: Profile[]; audio: AudioSnapshot; onChange: (p: Profile) => void; onDuplicate: () => void; onDelete: () => void }) {
  const [confirm, setConfirm] = useState(false);
  useEffect(() => setConfirm(false), [profile.id]);
  return (
    <div className="profile-bar">
      <input className="profile-name" value={profile.name} aria-label="Profile name" onChange={(e) => onChange({ ...profile, name: e.target.value })} />
      <div className="auto">
        <span className="auto-label">
          <Glyph name="bolt" size={15} /> Switch to this profile while using
        </span>
        <AppChips title="Apps that switch to this profile" apps={profile.autoApps} onChange={(autoApps) => onChange({ ...profile, autoApps })} audio={audio} empty="Any app you choose" />
      </div>
      <div className="profile-actions">
        <button className="ghost" onClick={onDuplicate} title="Make a copy of this profile">
          <Glyph name="copy" size={16} /> Duplicate
        </button>
        {profiles.length > 1 && (
          <button className={`ghost${confirm ? " danger" : ""}`} onClick={() => (confirm ? onDelete() : setConfirm(true))} onBlur={() => setConfirm(false)}>
            <Glyph name="trash" size={16} /> {confirm ? "Delete it" : "Delete"}
          </button>
        )}
      </div>
    </div>
  );
}

export function App() {
  const [init, setInit] = useState<Initial | null>(null);
  const [config, setConfig] = useState<Config | null>(null);
  const [live, setLive] = useState<Live | null>(null);
  const [audio, setAudio] = useState<AudioSnapshot>(emptyAudio);
  const [view, setView] = useState<View>("knobs");
  const [selected, setSelected] = useState(0);
  const saveTimer = useRef<number | undefined>(undefined);

  // Listen before asking for the snapshot, so nothing the backend sends in between is lost.
  useEffect(() => {
    let dead = false;
    const offs = Promise.all([
      listen<Live>("live", (e) => setLive(e.payload)),
      listen<AudioSnapshot>("audio", (e) => setAudio(e.payload)),
      listen<Config>("config", (e) => setConfig((old) => (old ? { ...old, activeProfile: e.payload.activeProfile } : e.payload))),
    ]);
    offs
      .then(() => api.initial())
      .then((i) => {
        if (dead) return;
        setInit(i);
        setConfig(i.config);
        setLive(i.snapshot.live.knobs.length ? i.snapshot.live : { ...i.snapshot.live, activeProfile: i.config.activeProfile, knobs: [] });
        setAudio(i.snapshot.audio);
      });
    return () => {
      dead = true;
      offs.then((fs) => fs.forEach((f) => f()));
    };
  }, []);

  const update = useCallback((next: Config) => {
    setConfig(next);
    window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(() => api.saveConfig(next), 300);
  }, []);

  if (!config || !live || !init) return <div className="loading" />;

  const activeId = config.profiles.some((p) => p.id === live.activeProfile) ? live.activeProfile : config.activeProfile;
  const profile = config.profiles.find((p) => p.id === activeId) ?? config.profiles[0];
  const knob = profile.knobs[selected];

  const setProfile = (p: Profile) => update({ ...config, profiles: config.profiles.map((q) => (q.id === p.id ? p : q)) });
  const setKnob = (k: Knob) => setProfile({ ...profile, knobs: profile.knobs.map((x, i) => (i === selected ? k : x)) });
  const activate = (id: string) => {
    setLive({ ...live, activeProfile: id });
    setConfig({ ...config, activeProfile: id });
    api.selectProfile(id);
  };
  const addProfile = (from: Profile) => {
    const p: Profile = { ...structuredClone(from), id: newId(), name: from === profile ? `${from.name} copy` : `Profile ${config.profiles.length + 1}`, autoApps: [] };
    const next = { ...config, profiles: [...config.profiles, p] };
    update(next);
    api.saveConfig(next).then(() => activate(p.id));
  };
  const deleteProfile = () => {
    const rest = config.profiles.filter((p) => p.id !== profile.id);
    const next = { ...config, profiles: rest, activeProfile: rest[0].id };
    update(next);
    api.saveConfig(next).then(() => activate(rest[0].id));
  };

  const win = getCurrentWindow();
  const accent = knob?.color ?? "#5b8cff";

  return (
    <div className="app" style={{ "--accent": accent } as CSSProperties}>
      <header className="titlebar" data-tauri-drag-region>
        <div className="brand" data-tauri-drag-region>
          <img src="/icon.png" width={20} height={20} alt="" />
          CamPanel
        </div>
        <nav className="views" aria-label="Views">
          {(
            [
              ["knobs", "Knobs"],
              ["mixer", "Mixer"],
              ["settings", "Settings"],
            ] as const
          ).map(([v, label]) => (
            <button key={v} className={view === v ? "on" : ""} aria-current={view === v} onClick={() => setView(v)}>
              <Glyph name={v} size={17} />
              {label}
            </button>
          ))}
        </nav>
        <div className="titlebar-fill" data-tauri-drag-region />
        <span className={`status${live.connected ? " ok" : ""}`} title={live.serial ? `Serial ${live.serial}` : undefined}>
          <span className="dot" />
          {live.connected ? "PCPanel Mini connected" : "Panel not connected"}
        </span>
        <div className="window-buttons">
          <button aria-label="Minimize" onClick={() => win.minimize()}>
            <Glyph name="minimize" size={16} />
          </button>
          <button aria-label="Close to tray" className="close" onClick={() => win.hide()}>
            <Glyph name="close" size={16} />
          </button>
        </div>
      </header>

      {view === "knobs" && (
        <main className="knobs-view">
          <div className="profile-tabs" role="tablist" aria-label="Profiles">
            {config.profiles.map((p) => (
              <button key={p.id} role="tab" aria-selected={p.id === profile.id} className={p.id === profile.id ? "on" : ""} onClick={() => activate(p.id)}>
                {p.name}
                {p.autoApps.length > 0 && <Glyph name="bolt" size={13} className="auto-mark" />}
              </button>
            ))}
            <button className="new-profile" onClick={() => addProfile(config.profiles[0])} aria-label="New profile">
              <Glyph name="plus" size={16} /> New
            </button>
          </div>
          <ProfileBar profile={profile} profiles={config.profiles} audio={audio} onChange={setProfile} onDuplicate={() => addProfile(profile)} onDelete={deleteProfile} />
          <Deck profile={profile} knobs={live.knobs} selected={selected} onSelect={setSelected} known={audio.known} focused={live.focused} profiles={config.profiles} outputs={audio.outputs} />
          {knob && (
            <KnobEditor
              key={`${profile.id}-${selected}`}
              index={selected}
              knob={knob}
              onChange={setKnob}
              profiles={config.profiles}
              audio={audio}
              placeholder={knobTitle({ ...knob, label: "" }, audio.known, live.focused)}
            />
          )}
        </main>
      )}
      {view === "mixer" && (
        <main className="page">
          <Mixer audio={audio} profile={profile} />
        </main>
      )}
      {view === "settings" && (
        <main className="page">
          <Settings
            config={config}
            onSettings={(settings) => update({ ...config, settings })}
            onReplaceConfig={(c) => setConfig(c)}
            pcpanelFound={init.pcpanelFound}
            pcpanelRunning={init.pcpanelRunning}
          />
        </main>
      )}
    </div>
  );
}
