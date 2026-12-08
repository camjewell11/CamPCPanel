import { useEffect, useRef, useState, type CSSProperties } from "react";
import { api } from "./api";
import { AppIcon, Glyph } from "./icons";
import type { AudioSnapshot, Profile } from "./types";

/** A volume slider that follows live values except while you drag it. */
function Level({ value, muted, color, onChange, label }: { value: number; muted: boolean; color?: string; onChange: (v: number) => void; label: string }) {
  const [drag, setDrag] = useState<number | null>(null);
  const last = useRef(0);
  useEffect(() => {
    if (drag === null) return;
    const now = Date.now();
    if (now - last.current > 40) {
      last.current = now;
      onChange(drag / 100);
    }
  }, [drag, onChange]);
  const v = drag ?? value;
  // Apps past 100% are boosted by a knob; the slider stops at 100 and the number shows the boost.
  return (
    <div className={`level-row${muted ? " muted" : ""}`} style={{ "--fill": `${Math.min(v, 100)}%`, ...(color ? { "--knob": color } : {}) } as CSSProperties}>
      <input
        type="range"
        min={0}
        max={100}
        value={Math.min(v, 100)}
        aria-label={label}
        onChange={(e) => setDrag(+e.target.value)}
        onPointerUp={() => {
          if (drag !== null) onChange(drag / 100);
          setDrag(null);
        }}
        onKeyUp={() => {
          if (drag !== null) onChange(drag / 100);
          setDrag(null);
        }}
      />
      <span className={`level-num${v > 100 && !muted ? " boosted" : ""}`}>{v}</span>
    </div>
  );
}

function MuteButton({ muted, onClick, label }: { muted: boolean; onClick: () => void; label: string }) {
  return (
    <button className={`icon-button${muted ? " danger" : ""}`} aria-pressed={muted} aria-label={label} title={muted ? "Unmute" : "Mute"} onClick={onClick}>
      <Glyph name={muted ? "muted" : "output"} size={18} />
    </button>
  );
}

export function Mixer({ audio, profile }: { audio: AudioSnapshot; profile: Profile }) {
  const out = audio.outputs.find((d) => d.isDefault);
  const inp = audio.inputs.find((d) => d.isDefault);
  const knobFor = (id: string) =>
    profile.knobs.map((k, i) => ({ k, i })).filter(({ k }) => (k.target.kind === "apps" && k.target.apps.includes(id)));

  return (
    <div className="mixer">
      <section className="mixer-devices">
        <div className="device-card">
          <div className="device-head">
            <Glyph name="output" size={20} />
            <select value={out?.id ?? ""} onChange={(e) => api.setDefaultOutput(e.target.value)} aria-label="Default output device">
              {audio.outputs.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.name}
                </option>
              ))}
            </select>
          </div>
          {out && audio.outputLevel && (
            <div className="device-controls">
              <Level label="Output volume" value={audio.outputLevel[0]} muted={audio.outputLevel[1]} onChange={(v) => api.setDeviceVolume(false, out.id, v)} />
              <MuteButton label="Mute output" muted={audio.outputLevel[1]} onClick={() => api.setDeviceMute(false, out.id, !audio.outputLevel![1])} />
            </div>
          )}
        </div>
        <div className="device-card">
          <div className="device-head">
            <Glyph name="mic" size={20} />
            <span className="truncate">{inp?.name ?? "No microphone"}</span>
          </div>
          {inp && audio.inputLevel && (
            <div className="device-controls">
              <Level label="Microphone volume" value={audio.inputLevel[0]} muted={audio.inputLevel[1]} onChange={(v) => api.setDeviceVolume(true, inp.id, v)} />
              <MuteButton label="Mute microphone" muted={audio.inputLevel[1]} onClick={() => api.setDeviceMute(true, inp.id, !audio.inputLevel![1])} />
            </div>
          )}
        </div>
      </section>

      <section className="mixer-apps" aria-label="Apps">
        {audio.apps.length === 0 && <p className="empty">No apps have sound open right now. Start something playing and it shows up here.</p>}
        {audio.apps.map((a) => {
          const knobs = knobFor(a.id);
          return (
            <div className="app-row" key={a.id}>
              <AppIcon app={a.id} known={audio.known} size={28} />
              <div className="app-meta">
                <span className="app-name truncate">
                  {a.name}
                  {a.playing && <span className="live-dot" title="Playing now" />}
                </span>
                <span className="app-knobs">
                  {knobs.length ? (
                    knobs.map(({ k, i }) => (
                      <span key={i} className="knob-tag" style={{ "--knob": k.color } as CSSProperties}>
                        Knob {i + 1}
                      </span>
                    ))
                  ) : (
                    <span className="hint">No knob</span>
                  )}
                </span>
              </div>
              <Level label={`${a.name} volume`} value={a.volume} muted={a.muted} color={knobs[0]?.k.color} onChange={(v) => api.setAppVolume(a.id, v)} />
              <MuteButton label={`Mute ${a.name}`} muted={a.muted} onClick={() => api.setAppMute(a.id, !a.muted)} />
            </div>
          );
        })}
      </section>
    </div>
  );
}
