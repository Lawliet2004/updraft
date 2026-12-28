// Shows the windows in a normal browser with made-up data, to work on how they
// look: `npm run dev`, then /preview/?window=bar&scene=running&theme=dark.
// Not part of the app.
import { emit } from "@tauri-apps/api/event";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type { EventKind, Overview, State } from "../src/types";

const query = new URLSearchParams(location.search);
const label = query.get("window") ?? "bar";
const scene = query.get("scene") ?? "idle";
const id = (index: number) => ({ response: "r", call: "c", index });

const overview: Overview = {
  version: "0.1.0",
  demo: false,
  state: "idle",
  settings: {
    provider: { kind: scene === "key" ? "open_ai_key" : "chat_gpt_plan" },
    model: { kind: "automatic" },
    speed: "balanced",
    shortcuts: {
      open: "ctrl+alt+space",
      stop: "ctrl+alt+backspace",
      resume: "ctrl+alt+enter",
      push_to_talk: "ctrl+alt+v",
    },
    voice: {
      enabled: scene === "listening" || scene === "voice",
      hands_free: false,
      microphone: null,
      language: "en",
      spoken_replies: false,
    },
    app_rules: { "excel.exe": "ask_every_time", "example.com": "never" },
    custom_instructions: "",
    overlay: { position: null, scale: 1, theme: (query.get("theme") ?? "light") as "light" },
    limits: { model_calls_per_task: 40, minutes_per_task: 10, daily_usd: 2 },
    history: true,
    privacy_accepted: scene !== "guide",
  },
  settings_problem: null,
  host_problem: null,
  account: {
    account: { email: "asha@example.com", sub: "s" },
    signed_in: scene !== "signed-out",
    plan_usage: true,
    expires_in_secs: 100,
    protection: "system",
  },
  signing_in: false,
  has_key: true,
  models: [{ slug: "gpt-6-luna", display_name: "GPT-6 Luna" }],
  models_problem: null,
  spent_today_usd: 0.42,
  taken_shortcuts: [],
};

const plan = (i: number, op: string, text: string): EventKind => ({
  type: "action_planned",
  id: id(i),
  op,
  label: text,
  private_label: "",
  target: { x: 200, y: 150 + i * 40, w: 180, h: 44 },
});
const sent = (i: number, ms: number): EventKind[] => [
  { type: "action_started", id: id(i) },
  { type: "action_ended", id: id(i), outcome: { result: "sent" }, ms },
];
const to = (state: State): EventKind => ({ type: "state_changed", from: "idle", to: state });
const start: EventKind[] = [
  to("thinking"),
  { type: "model_request", model: "gpt-6-luna", tier: 1, billing: "chat_gpt_plan", image: false },
  { type: "say", text: "Writing to Asha" },
  to("acting"),
  plan(0, "click", 'Click "New mail"'),
  ...sent(0, 34),
  { type: "checked", actions: [id(0)], passed: true, expected: "" },
  plan(1, "type", 'Type "asha@example.com" in "To"'),
  ...sent(1, 210),
  { type: "checked", actions: [id(1)], passed: false, expected: '"asha@example.com" in "To"' },
];
const scenes: Record<string, EventKind[]> = {
  idle: [],
  listening: [{ type: "transcript_partial", text: "Reply to Asha that Friday" }],
  running: [
    ...start,
    { type: "escalated", reason: "a check failed twice" },
    plan(2, "type", 'Type "Friday at one works for me. See you there!" in "Message"'),
    { type: "action_started", id: id(2) },
    plan(3, "key", "Press Ctrl+S"),
  ],
  approval: [
    ...start,
    to("needs_approval"),
    {
      type: "approval_asked",
      request: {
        id: "7",
        title: 'Click "Send"',
        reason: '"Send" sends or shares something.',
        app: "olk.exe",
        details: [
          ["Window", "New message"],
          ["To", "asha@example.com"],
          ["Subject", "Lunch on Friday"],
          ["Message", "Friday at one works for me.\nSee you there!"],
        ],
        editable_text: null,
      },
    },
  ],
  control: [...start, { type: "user_took_over" }, to("user_control")],
  limit: [
    ...start,
    {
      type: "notice",
      text: "Your ChatGPT plan has no usage left for this app. Your task is paused, and nothing else was charged.",
      help: "manage_usage",
    },
    to("paused"),
  ],
  finished: [
    ...start,
    to("finished"),
    {
      type: "task_ended",
      status: "done",
      summary: "The mail to Asha is sent.",
      evidence: "The message window closed and the inbox is back.",
    },
  ],
  target: [plan(0, "click", ""), { type: "action_started", id: id(0) }],
};

mockWindows(label);
mockIPC(
  (command) => {
    if (command === "overview") return overview;
    if (command === "overlay_place") return { x: 0, y: 0, scale: 1 };
    if (command === "microphones") return ["USB microphone"];
    if (command === "speech")
      return {
        state: {
          status: "ready",
          listening: scene === "listening",
          problem: null,
          download: scene === "voice" ? { done: 190_000_000, total: 475_273_363 } : null,
        },
        model: {
          name: "Nemotron 3.5 Streaming",
          license: "OpenMDW 1.1",
          bytes: 475_273_363,
          installed: false,
          experimental: false,
        },
      };
    if (command === "history")
      return [
        {
          ended_at: 1798000000,
          status: "done",
          models: ["gpt-6-luna"],
          steps: [{ label: 'Click "New mail"', outcome: { result: "sent" }, ms: 30 }],
        },
      ];
    return null;
  },
  { shouldMockEvents: true },
);
await import("../src/main");
document.documentElement.style.background =
  label === "settings" ? "" : "linear-gradient(120deg,#cfd8dc,#5a6d75)";
setTimeout(async () => {
  // `page=Voice` opens that page of the settings.
  for (const button of document.querySelectorAll<HTMLElement>("nav button"))
    if (button.textContent === query.get("page")) button.click();
  await emit(
    "events",
    (scenes[scene] ?? []).map((kind, seq) => ({ seq, task: "t", at_ms: 0, kind })),
  );
  if (scene === "target")
    await emit("marks", [
      {
        id: "1",
        shape: "circle",
        text: "Click here to change the font",
        area: { x: 480, y: 120, w: 90, h: 34 },
      },
      { id: "2", shape: "arrow", text: null, area: { x: 480, y: 330, w: 120, h: 34 } },
      { id: "3", shape: "highlight", text: "Your total", area: { x: 200, y: 330, w: 160, h: 34 } },
    ]);
}, 150);
