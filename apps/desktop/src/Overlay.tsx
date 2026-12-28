import { useCallback, useEffect, useRef, useState } from "react";
import { api, onEvents, onMarks } from "./api";
import { Icon } from "./Icon";
import type { AgentEvent, Mark, Rect } from "./types";

export interface Target {
  key: string;
  area: Rect;
  pressed: boolean;
}

/** The target that the agent is about to use, or using now. */
export function targetAfter(target: Target | null, events: AgentEvent[]): Target | null {
  for (const { kind } of events) {
    switch (kind.type) {
      case "action_planned":
        target = kind.target && {
          key: JSON.stringify(kind.id),
          area: kind.target,
          pressed: false,
        };
        break;
      case "action_started":
        if (target?.key === JSON.stringify(kind.id)) target = { ...target, pressed: true };
        break;
      case "action_ended":
        if (target?.key === JSON.stringify(kind.id)) target = null;
        break;
      case "stopped":
      case "user_took_over":
      case "approval_answered":
      case "task_ended":
        target = null;
        break;
    }
  }
  return target;
}

export function Overlay() {
  const [place, setPlace] = useState({ x: 0, y: 0, scale: 1 });
  const [target, setTarget] = useState<Target | null>(null);
  const [marks, setMarks] = useState<Mark[]>([]);
  const cursor = useRef({ x: -100, y: -100 });

  useEffect(() => {
    const load = () => void api.overlayPlace().then(setPlace).catch(console.error);
    load();
    window.addEventListener("resize", load);
    return () => window.removeEventListener("resize", load);
  }, []);
  onEvents(useCallback((events: AgentEvent[]) => setTarget((t) => targetAfter(t, events)), []));
  onMarks(setMarks);

  // The core works in desktop pixels. Pages have their own size and origin.
  const local = (r: Rect) => ({
    left: (r.x - place.x) / place.scale,
    top: (r.y - place.y) / place.scale,
    width: r.w / place.scale,
    height: r.h / place.scale,
  });
  const box = target && local(target.area);
  if (box) cursor.current = { x: box.left + box.width / 2, y: box.top + box.height / 2 };

  return (
    <div className="overlay" aria-hidden="true">
      {box && <div className={`target ${target.pressed ? "pressed" : ""}`} style={box} />}
      <svg
        className={`ghost ${target ? "shown" : ""}`}
        viewBox="0 0 24 24"
        style={{ transform: `translate(${cursor.current.x}px, ${cursor.current.y}px)` }}
      >
        <path d="M3 2l16 9.500-7 1.800L8.500 20z" />
      </svg>
      {marks.map((mark) => (
        <div key={mark.id} className={`annotation ${mark.shape}`} style={local(mark.area)}>
          {mark.shape === "arrow" && (
            <svg viewBox="0 0 60 60" className="arrow">
              <path d="M6 6l40 40M46 22v24H22" />
            </svg>
          )}
          {mark.text && <p>{mark.text}</p>}
          <button type="button" tabIndex={-1} onClick={() => void api.removeMark(mark.id)}>
            <Icon name="cross" />
          </button>
        </div>
      ))}
    </div>
  );
}
