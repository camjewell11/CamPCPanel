import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import { api, appName } from "./api";
import { maxLevel } from "./describe";
import { AppIcon, Glyph } from "./icons";
import type { Action, AudioSnapshot, DeviceRange, Knob, MediaKey, Profile, Target, WindowApp } from "./types";
import { SYSTEM_SOUNDS } from "./types";

const SWATCHES = ["#3ddc84", "#1ca704", "#5b8cff", "#1149f5", "#8b6cff", "#ff5cc8", "#ff5c7a", "#ff0000", "#ff3d00", "#ffb020", "#f4f5f8", "#000000"];

function Segmented<T extends string>({ value, options, onChange }: { value: T; options: { value: T; label: string; glyph?: string }[]; onChange: (v: T) => void }) {
  return (
    <div className="segmented" role="radiogroup">
      {options.map((o) => (
        <button key={o.value} role="radio" aria-checked={value === o.value} className={value === o.value ? "on" : ""} onClick={() => onChange(o.value)}>
          {o.glyph && <Glyph name={o.glyph} size={16} />}
          {o.label}
        </button>
      ))}
    </div>
  );
}

function Field({ label, children, hint }: { label: string; children: ReactNode; hint?: string }) {
  return (
    <label className="field">
      <span className="field-label">{label}</span>
      {children}
      {hint && <span className="hint">{hint}</span>}
    </label>
  );
}

// ---------- app picker ----------

function AppPicker({ selected, onChange, audio, onClose, title }: { selected: string[]; onChange: (apps: string[]) => void; audio: AudioSnapshot; onClose: () => void; title: string }) {
  const [query, setQuery] = useState("");
  const [windows, setWindows] = useState<WindowApp[]>([]);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    api.windowApps().then(setWindows).catch(() => {});
    const down = (e: MouseEvent) => ref.current && !ref.current.contains(e.target as Node) && onClose();
    const key = (e: globalThis.KeyboardEvent) => e.key === "Escape" && onClose();
    setTimeout(() => window.addEventListener("mousedown", down));
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("mousedown", down);
      window.removeEventListener("keydown", key);
    };
  }, [onClose]);

  const known = audio.known;
  const playing = audio.apps.map((a) => a.id);
  const open_ = windows.map((w) => w.id).filter((id) => !playing.includes(id));
  const seen = Object.keys(known)
    .filter((id) => !playing.includes(id) && !open_.includes(id))
    .sort((a, b) => appName(a, known).localeCompare(appName(b, known)));
  const extra = selected.filter((id) => !playing.includes(id) && !open_.includes(id) && !seen.includes(id));
  const q = query.trim().toLowerCase();
  const match = (id: string) => !q || id.includes(q) || appName(id, known).toLowerCase().includes(q);
  const toggle = (id: string) => onChange(selected.includes(id) ? selected.filter((a) => a !== id) : [...selected, id]);
  const typed = q && !q.includes(" ") ? (q.endsWith(".exe") ? q : `${q}.exe`) : "";
  const all = [...playing, ...open_, ...seen, ...extra, SYSTEM_SOUNDS];

  const browse = async () => {
    const file = await open({ filters: [{ name: "Programs", extensions: ["exe"] }], multiple: false });
    if (typeof file === "string") {
      const id = file.split(/[\\/]/).pop()!.toLowerCase();
      if (!selected.includes(id)) onChange([...selected, id]);
    }
  };

  const group = (label: string, ids: string[]) => {
    const shown = ids.filter(match);
    if (!shown.length) return null;
    return (
      <div className="picker-group">
        <div className="picker-heading">{label}</div>
        {shown.map((id) => (
          <button key={id} className={`picker-row${selected.includes(id) ? " on" : ""}`} onClick={() => toggle(id)}>
            <AppIcon app={id} known={known} size={20} path={windows.find((w) => w.id === id)?.path} />
            <span className="truncate">{id === SYSTEM_SOUNDS ? "System sounds" : windows.find((w) => w.id === id)?.name ?? appName(id, known)}</span>
            <span className="exe truncate">{id === SYSTEM_SOUNDS ? "" : id}</span>
            <span className="tick">{selected.includes(id) && <Glyph name="check" size={16} />}</span>
          </button>
        ))}
      </div>
    );
  };

  return (
    <div className="picker" ref={ref} role="dialog" aria-label={title}>
      <input autoFocus className="picker-search" placeholder="Search, or type an exe name" value={query} onChange={(e) => setQuery(e.target.value)} />
      <div className="picker-list">
        {group("Playing sound", playing)}
        {group("Open windows", open_)}
        {group("Seen before", [...seen, ...extra])}
        {group("Windows", [SYSTEM_SOUNDS])}
        {typed && !all.includes(typed) && (
          <button className="picker-row add" onClick={() => toggle(typed)}>
            <Glyph name="plus" size={18} />
            <span>Add “{typed}”</span>
          </button>
        )}
      </div>
      <div className="picker-foot">
        <button className="ghost" onClick={browse}>
          <Glyph name="folder" size={16} /> Browse for a program
        </button>
        <button className="primary small" onClick={onClose}>
          Done
        </button>
      </div>
    </div>
  );
}

export function AppChips({ apps, onChange, audio, empty, title }: { apps: string[]; onChange: (apps: string[]) => void; audio: AudioSnapshot; empty: string; title: string }) {
  const [picking, setPicking] = useState(false);
  const close = useMemo(() => () => setPicking(false), []);
  return (
    <div className="chips-wrap">
      <div className="chips">
        {apps.length === 0 && <span className="chips-empty">{empty}</span>}
        {apps.map((id) => (
          <span className="chip" key={id}>
            <AppIcon app={id} known={audio.known} size={16} />
            {appName(id, audio.known)}
            {audio.apps.some((a) => a.id === id && a.playing) && <span className="live-dot" title="Playing now" />}
            <button aria-label={`Remove ${appName(id, audio.known)}`} onClick={() => onChange(apps.filter((a) => a !== id))}>
              <Glyph name="close" size={12} />
            </button>
          </span>
        ))}
        <button className="chip add" onClick={() => setPicking((p) => !p)}>
          <Glyph name="plus" size={14} /> {apps.length ? "Add" : "Choose apps"}
        </button>
      </div>
      {picking && <AppPicker selected={apps} onChange={onChange} audio={audio} onClose={close} title={title} />}
    </div>
  );
}

// ---------- target ----------

function TargetEditor({ target, onChange, audio }: { target: Target; onChange: (t: Target) => void; audio: AudioSnapshot }) {
  const kind = target.kind;
  const setKind = (k: Target["kind"]) => {
    if (k === kind) return;
    const apps = target.kind === "apps" || target.kind === "allExcept" ? target.apps : [];
    if (k === "apps" || k === "allExcept") onChange({ kind: k, apps });
    else if (k === "master" || k === "mic") onChange({ kind: k, device: null });
    else onChange({ kind: k } as Target);
  };
  return (
    <div className="stack">
      <Segmented
        value={kind}
        onChange={setKind}
        options={[
          { value: "apps", label: "Apps", glyph: "app" },
          { value: "focused", label: "Focused app", glyph: "focused" },
          { value: "allExcept", label: "All except", glyph: "except" },
          { value: "master", label: "Output", glyph: "output" },
          { value: "mic", label: "Mic", glyph: "mic" },
          { value: "none", label: "Nothing", glyph: "none" },
        ]}
      />
      {target.kind === "apps" && (
        <AppChips title="Apps this knob controls" apps={target.apps} onChange={(apps) => onChange({ kind: "apps", apps })} audio={audio} empty="Pick one app, or several to turn them together." />
      )}
      {target.kind === "allExcept" && (
        <AppChips title="Apps this knob leaves alone" apps={target.apps} onChange={(apps) => onChange({ kind: "allExcept", apps })} audio={audio} empty="Turns every app with sound. Add apps to leave them alone." />
      )}
      {target.kind === "focused" && <p className="note">Turns whichever app is in the foreground. Shell windows like the taskbar and Start are skipped, so you can click them without losing your place.</p>}
      {(target.kind === "master" || target.kind === "mic") && (
        <Field label={target.kind === "master" ? "Output device" : "Input device"}>
          <select value={target.device ?? ""} onChange={(e) => onChange({ kind: target.kind, device: e.target.value || null })}>
            <option value="">Default device (follows Windows)</option>
            {(target.kind === "master" ? audio.outputs : audio.inputs).map((d) => (
              <option key={d.id} value={d.id}>
                {d.name}
              </option>
            ))}
            {target.device && !(target.kind === "master" ? audio.outputs : audio.inputs).some((d) => d.id === target.device) && (
              <option value={target.device}>Disconnected device</option>
            )}
          </select>
        </Field>
      )}
    </div>
  );
}

// ---------- actions ----------

const ACTIONS: { value: Action["kind"]; label: string }[] = [
  { value: "none", label: "Nothing" },
  { value: "mute", label: "Mute what this knob controls" },
  { value: "media", label: "Media key" },
  { value: "muteMic", label: "Mute microphone" },
  { value: "cycleOutput", label: "Switch to the next output device" },
  { value: "setOutput", label: "Switch to a specific output device" },
  { value: "nextProfile", label: "Switch to the next profile" },
  { value: "profile", label: "Switch to a profile" },
  { value: "keys", label: "Press a keyboard shortcut" },
  { value: "launch", label: "Open a program, file, or link" },
];

function defaultAction(kind: Action["kind"], profiles: Profile[], audio: AudioSnapshot): Action {
  switch (kind) {
    case "media":
      return { kind, key: "playPause" };
    case "cycleOutput":
      return { kind, devices: [] };
    case "setOutput":
      return { kind, device: audio.outputs[0]?.id ?? "" };
    case "profile":
      return { kind, id: profiles[0]?.id ?? "" };
    case "launch":
      return { kind, path: "", args: "" };
    case "keys":
      return { kind, combo: "" };
    default:
      return { kind } as Action;
  }
}

const KEY_NAMES: Record<string, string> = {
  ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left", ArrowRight: "Right", " ": "Space", Escape: "Esc",
  Delete: "Delete", Insert: "Insert", Home: "Home", End: "End", PageUp: "PageUp", PageDown: "PageDown",
  Enter: "Enter", Tab: "Tab", Backspace: "Backspace", PrintScreen: "PrintScreen", Pause: "Pause",
  MediaPlayPause: "PlayPause", MediaTrackNext: "NextTrack", MediaTrackPrevious: "PrevTrack",
  AudioVolumeUp: "VolumeUp", AudioVolumeDown: "VolumeDown", AudioVolumeMute: "VolumeMute",
};

function keyName(e: KeyboardEvent): string | null {
  if (["Control", "Shift", "Alt", "Meta", "OS"].includes(e.key)) return null;
  if (/^Key[A-Z]$/.test(e.code)) return e.code.slice(3);
  if (/^Digit\d$/.test(e.code)) return e.code.slice(5);
  if (/^Numpad\d$/.test(e.code)) return `Num${e.code.slice(6)}`;
  if (/^F\d{1,2}$/.test(e.key)) return e.key;
  if (KEY_NAMES[e.key]) return KEY_NAMES[e.key];
  if (e.key.length === 1) return e.key === "+" || e.key === "=" ? "Plus" : e.key === "-" ? "Minus" : e.key;
  return null;
}

function ShortcutInput({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const [recording, setRecording] = useState(false);
  return (
    <input
      className={`shortcut${recording ? " recording" : ""}`}
      readOnly
      value={recording ? "Press the keys now" : value || "Click, then press a shortcut"}
      onFocus={() => setRecording(true)}
      onBlur={() => setRecording(false)}
      onKeyDown={(e) => {
        e.preventDefault();
        const k = keyName(e);
        if (!k) return;
        const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Win"].filter(Boolean);
        onChange([...mods, k].join("+"));
        (e.target as HTMLInputElement).blur();
      }}
    />
  );
}

function ActionEditor({ action, onChange, profiles, audio, label }: { action: Action; onChange: (a: Action) => void; profiles: Profile[]; audio: AudioSnapshot; label: string }) {
  const browse = async () => {
    const file = await open({ multiple: false });
    if (typeof file === "string" && action.kind === "launch") onChange({ ...action, path: file });
  };
  return (
    <div className="stack tight">
      <Field label={label}>
        <select value={action.kind} onChange={(e) => onChange(defaultAction(e.target.value as Action["kind"], profiles, audio))}>
          {ACTIONS.map((a) => (
            <option key={a.value} value={a.value}>
              {a.label}
            </option>
          ))}
        </select>
      </Field>
      {action.kind === "media" && (
        <Segmented<MediaKey>
          value={action.key}
          onChange={(key) => onChange({ kind: "media", key })}
          options={[
            { value: "playPause", label: "Play / pause" },
            { value: "previous", label: "Previous" },
            { value: "next", label: "Next" },
            { value: "stop", label: "Stop" },
          ]}
        />
      )}
      {action.kind === "setOutput" && (
        <select value={action.device} onChange={(e) => onChange({ kind: "setOutput", device: e.target.value })}>
          {audio.outputs.map((d) => (
            <option key={d.id} value={d.id}>
              {d.name}
            </option>
          ))}
        </select>
      )}
      {action.kind === "cycleOutput" && (
        <div className="checks">
          <span className="hint">Cycle through these (none ticked means all of them):</span>
          {audio.outputs.map((d) => (
            <label key={d.id} className="check">
              <input
                type="checkbox"
                checked={action.devices.includes(d.id)}
                onChange={(e) => onChange({ kind: "cycleOutput", devices: e.target.checked ? [...action.devices, d.id] : action.devices.filter((x) => x !== d.id) })}
              />
              {d.name}
            </label>
          ))}
        </div>
      )}
      {action.kind === "profile" && (
        <select value={action.id} onChange={(e) => onChange({ kind: "profile", id: e.target.value })}>
          {profiles.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
      )}
      {action.kind === "keys" && <ShortcutInput value={action.combo} onChange={(combo) => onChange({ kind: "keys", combo })} />}
      {action.kind === "launch" && (
        <>
          <div className="row">
            <input placeholder="Program, file, or https:// link" value={action.path} onChange={(e) => onChange({ ...action, path: e.target.value })} />
            <button className="ghost" onClick={browse}>
              Browse
            </button>
          </div>
          <input placeholder="Arguments (optional)" value={action.args} onChange={(e) => onChange({ ...action, args: e.target.value })} />
        </>
      )}
    </div>
  );
}

// ---------- knob ----------

const sameDevice = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

/** Keeps a range inside what a target allows. */
function clampRange<T extends { min: number; max: number }>(r: T, cap: number): T {
  const max = Math.min(r.max, cap);
  return { ...r, max, min: Math.min(r.min, max) };
}

export function KnobEditor({ index, knob, onChange, profiles, audio, placeholder }: { index: number; knob: Knob; onChange: (k: Knob) => void; profiles: Profile[]; audio: AudioSnapshot; placeholder: string }) {
  const set = (patch: Partial<Knob>) => onChange({ ...knob, ...patch });
  const cap = maxLevel(knob.target);
  // Which range the slider edits: "" is the general one, otherwise an output device's own.
  const [rangeOn, setRangeOn] = useState("");
  const perDevice = knob.target.kind !== "mic" && knob.target.kind !== "none";
  const ranges = knob.ranges ?? [];
  const own = rangeOn ? ranges.find((r) => sameDevice(r.device, rangeOn)) : undefined;
  const { min, max } = own ?? knob;
  const deviceName = (id: string) => audio.outputs.find((d) => sameDevice(d.id, id))?.name ?? ranges.find((r) => sameDevice(r.device, id))?.name ?? "Unplugged device";
  const setRange = (r: { min: number; max: number }) => {
    if (!rangeOn) return set(r);
    const next: DeviceRange = { device: own?.device ?? rangeOn, name: deviceName(rangeOn), ...r };
    set({ ranges: [...ranges.filter((x) => !sameDevice(x.device, rangeOn)), next] });
  };
  const unplugged = ranges.filter((r) => !audio.outputs.some((d) => sameDevice(d.id, r.device)));
  return (
    <section className="editor" aria-label={`Knob ${index + 1}`}>
      <div className="editor-col wide">
        <h2>Turning knob {index + 1} controls</h2>
        <TargetEditor
          target={knob.target}
          onChange={(target) =>
            set({
              target,
              ...clampRange({ min: knob.min, max: knob.max }, maxLevel(target)),
              ranges: target.kind === "mic" || target.kind === "none" ? [] : ranges.map((r) => clampRange(r, maxLevel(target))),
            })
          }
          audio={audio}
        />
        <div className="range-block">
          <Field
            label={`Range ${min}% to ${max}%`}
            hint={
              rangeOn && !own
                ? "This device uses the general range until you change it here."
                : cap > 100
                  ? "The knob's full turn covers this part of the volume. Past 100% boosts the app: Windows turns up and everything else turns down to match."
                  : "The knob's full turn covers this part of the volume."
            }
          >
            {perDevice && (
              <div className="row range-device">
                <select value={rangeOn} onChange={(e) => setRangeOn(e.target.value)} aria-label="Output device for this range">
                  <option value="">Any output device</option>
                  {audio.outputs.map((d) => (
                    <option key={d.id} value={d.id}>
                      {d.name}
                      {d.isDefault ? ", in use" : ""}
                      {ranges.some((r) => sameDevice(r.device, d.id)) ? ", own range" : ""}
                    </option>
                  ))}
                  {unplugged.map((r) => (
                    <option key={r.device} value={r.device}>
                      {r.name || "Unplugged device"}, unplugged, own range
                    </option>
                  ))}
                </select>
                {own && (
                  <button className="ghost" onClick={() => (set({ ranges: ranges.filter((r) => r !== own) }), setRangeOn(""))}>
                    Use the general range
                  </button>
                )}
              </div>
            )}
            <div
              className={`dual${cap > 100 ? " boostable" : ""}`}
              style={
                {
                  "--lo": `${(min / cap) * 100}%`,
                  "--hi": `${(max / cap) * 100}%`,
                  "--full": `${(100 / cap) * 100}%`,
                  // Where 100% falls inside the selected stretch; past it the fill turns to the boost colour.
                  "--split": `${max <= min ? 100 : Math.min(100, Math.max(0, ((100 - min) / (max - min)) * 100))}%`,
                } as CSSProperties
              }
            >
              <input type="range" min={0} max={cap} value={min} aria-label="Lowest volume" onChange={(e) => setRange({ min: Math.min(+e.target.value, max), max })} />
              <input type="range" min={0} max={cap} value={max} aria-label="Highest volume" onChange={(e) => setRange({ min, max: Math.max(+e.target.value, min) })} />
            </div>
          </Field>
          <Field label="Response">
            <Segmented
              value={knob.curve}
              onChange={(curve) => set({ curve })}
              options={[
                { value: "linear", label: "Even" },
                { value: "fine", label: "Finer at low volume" },
              ]}
            />
          </Field>
        </div>
      </div>
      <div className="editor-col">
        <h2>Pressing it</h2>
        <ActionEditor label="Press" action={knob.press} onChange={(press) => set({ press })} profiles={profiles} audio={audio} />
        <ActionEditor label="Hold for half a second" action={knob.hold} onChange={(hold) => set({ hold })} profiles={profiles} audio={audio} />
      </div>
      <div className="editor-col">
        <h2>Ring and name</h2>
        <div className="swatches" role="radiogroup" aria-label="Ring color">
          {SWATCHES.map((c) => (
            <button key={c} role="radio" aria-checked={knob.color === c} aria-label={c === "#000000" ? "Off" : c} className={`swatch${knob.color === c ? " on" : ""}${c === "#000000" ? " off" : ""}`} style={{ background: c }} onClick={() => set({ color: c })} />
          ))}
          <label className="swatch custom" title="Any color">
            <input type="color" value={knob.color} onChange={(e) => set({ color: e.target.value })} />
          </label>
        </div>
        <Field label="Name" hint={knob.target.kind === "focused" ? "The focused app's name is always shown for this knob." : undefined}>
          <input value={knob.label} placeholder={placeholder} onChange={(e) => set({ label: e.target.value })} />
        </Field>
      </div>
    </section>
  );
}
