const paths: Record<string, string> = {
  click: "M5 3l11 6.5-4.8 1.3L8.6 15z",
  type: "M4 5h12M10 5v11M7.5 16h5",
  key: "M3 6h14v8H3zM6 9h.01M9 9h.01M12 9h.01M7 11.5h6",
  scroll: "M10 3v14M6.5 6.5L10 3l3.5 3.5M6.5 13.5L10 17l3.5-3.5",
  drag: "M10 3v14M3 10h14M8 5l2-2 2 2M8 15l2 2 2-2M5 8l-2 2 2 2M15 8l2 2-2 2",
  hover: "M10 10h.01M10 4a6 6 0 100 12 6 6 0 000-12z",
  open_app: "M4 4h12v12H4zM4 7.5h12",
  open_url:
    "M10 3a7 7 0 100 14 7 7 0 000-14zM3 10h14M10 3c4 4.500 4 9.500 0 14M10 3c-4 4.500-4 9.500 0 14",
  wait: "M10 3a7 7 0 100 14 7 7 0 000-14zM10 6v4l2.500 2",
  annotate: "M4 16l1-4 8-8 3 3-8 8zM11.500 5.500l3 3",
  clear_annotations: "M4 16h12M6 13l7-9 3 2.500-6 6.500z",
  person: "M10 4a3 3 0 100 6 3 3 0 000-6zM4 17c.5-3.500 2.800-5 6-5s5.500 1.500 6 5",
  model: "M10 3l1.800 5.200L17 10l-5.200 1.800L10 17l-1.800-5.200L3 10l5.200-1.800z",
  stop: "M5.500 5.500h9v9h-9z",
  warning: "M10 3.500l7 12.500H3zM10 8.500v3.500M10 14h.01",
  check: "M4.500 10.500l3.500 3.500 7.500-8",
  cross: "M5.500 5.500l9 9M14.500 5.500l-9 9",
  dash: "M5 10h10",
  sent: "M4 10h11M11 6l4 4-4 4",
  ring: "M10 5a5 5 0 100 10 5 5 0 000-10z",
  busy: "M10 4a6 6 0 016 6",
  logo: "M4.500 15c2.500-.5 4-2 4-5.500V5M5.500 8l3-3 3 3M11 15.500c3-.3 4.500-2.300 4.500-5.500V8M13 10l2.500-2.500L18 10",
  settings:
    "M10 7.500a2.500 2.500 0 100 5 2.500 2.500 0 000-5zM10 3v2M10 15v2M3 10h2M15 10h2M5 5l1.500 1.500M13.500 13.500L15 15M15 5l-1.500 1.500M6.500 13.500L5 15",
  hand: "M6.500 10V6a1 1 0 012 0v3V4.500a1 1 0 012 0V9 5a1 1 0 012 0v5-3a1 1 0 012 0v5c0 3-1.800 5-4.500 5S6 15.500 5 13l-1.500-2.800c.8-.8 2-.6 3 .8z",
  up: "M5 12l5-5 5 5",
  down: "M5 8l5 5 5-5",
};

export function Icon({ name, className }: { name: string; className?: string }) {
  return (
    <svg viewBox="0 0 20 20" aria-hidden="true" className={`icon ${className ?? ""}`}>
      <path d={paths[name] ?? paths["ring"]} />
    </svg>
  );
}
