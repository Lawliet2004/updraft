import { useEffect, useRef } from "react";
import { Icon } from "./Icon";
import type { Row, RowStatus } from "./view";

const status: Record<RowStatus, { icon: string; text: string }> = {
  planned: { icon: "ring", text: "Planned" },
  running: { icon: "busy", text: "Running" },
  sent: { icon: "sent", text: "Sent, not checked" },
  done: { icon: "check", text: "Done and checked" },
  unconfirmed: { icon: "warning", text: "Sent, but the result was not seen" },
  failed: { icon: "cross", text: "Failed" },
  cancelled: { icon: "dash", text: "Cancelled" },
  info: { icon: "ring", text: "" },
};

const duration = (ms: number) => (ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`);

export function Timeline({ rows }: { rows: Row[] }) {
  const end = useRef<HTMLLIElement>(null);
  useEffect(() => {
    end.current?.scrollIntoView({ block: "nearest" });
  }, [rows.length]);
  return (
    <ol className="timeline" aria-label="Steps">
      {rows.map((row, i) => (
        <li key={row.key} className={`row ${row.status}`} ref={i === rows.length - 1 ? end : null}>
          <Icon name={row.icon} className="kind" />
          <span className="label">
            {row.label}
            {row.note && <span className="note">{row.note}</span>}
          </span>
          {row.ms !== null && <span className="ms">{duration(row.ms)}</span>}
          {row.status !== "info" && (
            <span className="mark" title={status[row.status].text}>
              <Icon name={status[row.status].icon} />
              <span className="hidden">{status[row.status].text}</span>
            </span>
          )}
        </li>
      ))}
    </ol>
  );
}
