import { useEffect, useRef, useState, type CSSProperties } from "react";
import { useEvent } from "./api";
import { AppIcon, Glyph } from "./icons";
import type { OverlayInfo } from "./types";

/** The card shown near the taskbar while a knob turns. Rust shows and hides the window; this fades the card. */
export function Overlay() {
  const [info, setInfo] = useState<OverlayInfo | null>(null);
  const [visible, setVisible] = useState(false);
  const timer = useRef<number | undefined>(undefined);

  useEvent<OverlayInfo>("overlay", (i) => {
    setInfo(i);
    setVisible(true);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setVisible(false), 1300);
  });
  useEffect(() => () => window.clearTimeout(timer.current), []);

  if (!info) return null;
  const level = info.level;
  return (
    <div className={`overlay${visible ? " in" : ""}${info.muted ? " muted" : ""}`} style={{ "--knob": info.color } as CSSProperties}>
      <div className="overlay-icon">
        {info.app ? <AppIcon app={info.app} known={{}} size={30} /> : <Glyph name={info.muted && (info.glyph === "output" || info.glyph === "mic") ? "muted" : info.glyph} size={26} />}
      </div>
      <div className="overlay-text">
        <span className="overlay-title">{info.title}</span>
        <span className="overlay-detail">{info.muted ? "Muted" : info.detail}</span>
      </div>
      {level !== null && (
        <span className="overlay-level">
          {level}
          <small>%</small>
        </span>
      )}
      {level !== null && (
        <div className="overlay-bar">
          <span style={{ width: `${level}%` }} />
        </div>
      )}
    </div>
  );
}
