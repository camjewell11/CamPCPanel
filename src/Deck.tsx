import type { CSSProperties } from "react";
import { actionSummary, boostDb, knobTitle, targetGlyph } from "./describe";
import { AppIcon, Glyph } from "./icons";
import type { AppInfo, Device, KnobLive, Profile } from "./types";

const R = 66;
const C = 2 * Math.PI * R;
const SWEEP = (C * 270) / 360;

function Dial({ live, selected }: { live: KnobLive; selected: boolean }) {
  const level = live.level ?? 0;
  const pos = live.position ?? live.level ?? 0;
  const angle = 135 + (270 * pos) / 100;
  const off = live.level === null;
  return (
    <svg className={`dial${live.pressed ? " pressed" : ""}${selected ? " selected" : ""}`} viewBox="0 0 168 168" aria-hidden>
      <defs>
        <radialGradient id="cap" cx="40%" cy="32%" r="75%">
          <stop offset="0" stopColor="#4a505b" />
          <stop offset="0.55" stopColor="#2b2f37" />
          <stop offset="1" stopColor="#1d2026" />
        </radialGradient>
      </defs>
      <circle className="track" cx="84" cy="84" r={R} strokeDasharray={`${SWEEP} ${C}`} transform="rotate(135 84 84)" />
      {!off && (
        <circle
          className={`level${live.muted ? " muted" : ""}`}
          cx="84"
          cy="84"
          r={R}
          strokeDasharray={`${Math.max(0.01, (SWEEP * Math.min(level, 100)) / 100)} ${C}`}
          transform="rotate(135 84 84)"
        />
      )}
      {!off && !live.muted && level > 100 && (
        <circle className="boost" cx="84" cy="84" r={R} strokeDasharray={`${(SWEEP * (level - 100)) / 100} ${C}`} transform="rotate(135 84 84)" />
      )}
      <circle cx="84" cy="84" r="49" className="knurl" />
      <circle cx="84" cy="84" r="45" fill="url(#cap)" />
      <g transform={`rotate(${angle} 84 84)`} className="pointer">
        <line x1="106" y1="84" x2="124" y2="84" />
      </g>
    </svg>
  );
}

interface Props {
  profile: Profile;
  knobs: KnobLive[];
  selected: number;
  onSelect: (i: number) => void;
  known: Record<string, AppInfo>;
  focused: string | null;
  profiles: Profile[];
  outputs: Device[];
}

export function Deck({ profile, knobs, selected, onSelect, known, focused, profiles, outputs }: Props) {
  return (
    <div className="deck" role="tablist" aria-label="Knobs">
      {profile.knobs.map((k, i) => {
        const live = knobs[i] ?? { position: null, level: null, muted: false, pressed: false };
        const app = k.target.kind === "apps" ? k.target.apps[0] : k.target.kind === "focused" ? focused : null;
        const lit = live.level === null ? 0.1 : live.muted ? 0.06 : 0.14 + (0.3 * Math.min(live.level, 100)) / 100;
        return (
          <button
            key={i}
            role="tab"
            aria-selected={selected === i}
            className={`slot${selected === i ? " selected" : ""}`}
            style={{ "--knob": k.color, "--lit": lit } as CSSProperties}
            onClick={() => onSelect(i)}
          >
            <span className="bloom" />
            <Dial live={live} selected={selected === i} />
            <span className="slot-name">
              {app ? <AppIcon app={app} known={known} size={18} /> : <Glyph name={targetGlyph(k.target)} size={17} />}
              <span className="truncate">{knobTitle(k, known, focused)}</span>
            </span>
            <span className={`slot-level${!live.muted && (live.level ?? 0) > 100 ? " boosted" : ""}`} title={(live.level ?? 0) > 100 ? `Boosted ${boostDb(live.level ?? 0)}` : undefined}>
              {live.muted ? (
                <span className="muted-tag">
                  <Glyph name="muted" size={16} /> Muted
                </span>
              ) : live.level === null ? (
                <span className="idle">{k.target.kind === "none" ? "Unassigned" : "Not playing"}</span>
              ) : (
                <>
                  {live.level}
                  <small>%</small>
                </>
              )}
            </span>
            <span className="slot-press">
              <span className="truncate">
                <b>Press</b> {actionSummary(k.press, profiles, outputs)}
              </span>
              {k.hold.kind !== "none" && (
                <span className="truncate">
                  <b>Hold</b> {actionSummary(k.hold, profiles, outputs)}
                </span>
              )}
            </span>
          </button>
        );
      })}
    </div>
  );
}
