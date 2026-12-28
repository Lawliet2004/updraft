import { emit } from "@tauri-apps/api/event";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { Bar } from "./Bar";
import { targetAfter } from "./Overlay";
import { SettingsWindow } from "./Settings";
import type { AgentEvent, EventKind, Overview } from "./types";

const base: Overview = {
  version: "0.1.0",
  demo: false,
  state: "idle",
  settings: {
    provider: { kind: "chat_gpt_plan" },
    model: { kind: "automatic" },
    speed: "balanced",
    shortcuts: {
      open: "ctrl+alt+space",
      stop: "ctrl+alt+backspace",
      resume: "ctrl+alt+enter",
      push_to_talk: "ctrl+alt+v",
    },
    voice: {
      enabled: false,
      hands_free: false,
      microphone: null,
      language: "en",
      spoken_replies: false,
    },
    app_rules: { "excel.exe": "ask_every_time" },
    custom_instructions: "",
    overlay: { position: null, scale: 1, theme: "system" },
    limits: { model_calls_per_task: 40, minutes_per_task: 10, daily_usd: null },
    history: true,
    privacy_accepted: true,
  },
  settings_problem: null,
  host_problem: null,
  account: {
    account: { email: "a@example.com", sub: "s" },
    signed_in: true,
    plan_usage: true,
    expires_in_secs: 100,
    protection: "system",
  },
  signing_in: false,
  has_key: false,
  models: [{ slug: "gpt-6-luna", display_name: "Luna" }],
  models_problem: null,
  spent_today_usd: null,
  taken_shortcuts: [],
};

const noSpeech = {
  state: { status: "off", listening: false, problem: null, download: null },
  model: null,
};

let calls: [string, unknown][] = [];
const start = (
  overview: Overview,
  fail: Record<string, unknown> = {},
  answers: Record<string, unknown> = {},
) => {
  calls = [];
  mockWindows("bar");
  mockIPC(
    (command, args) => {
      calls.push([command, args]);
      if (command in fail) throw fail[command];
      if (command in answers) return answers[command];
      if (command === "overview") return overview;
      if (command === "speech") return noSpeech;
      if (command === "history") return [];
      return null;
    },
    { shouldMockEvents: true },
  );
};
const called = (name: string) => calls.filter(([c]) => c === name).map(([, args]) => args);
let seq = 0;
const send = (...kinds: EventKind[]) =>
  act(async () => {
    await emit(
      "events",
      kinds.map((kind): AgentEvent => ({ seq: seq++, task: "t", at_ms: 0, kind })),
    );
  });
beforeEach(() => {
  seq = 0;
});

const approval: EventKind = {
  type: "approval_asked",
  request: {
    id: "7",
    title: 'Type "hi" in "Message"',
    reason: "Enter would send this message.",
    app: "slack.exe",
    details: [
      ["Window", "general"],
      ["Text", "hi\n"],
    ],
    editable_text: "hi\n",
  },
};

describe("bar", () => {
  it("submits and shows a refusal with the way out", async () => {
    start(base, { submit: { code: "consent", text: "Please read it first." } });
    render(<Bar />);
    await userEvent.type(await screen.findByLabelText("Your request"), "open mail{Enter}");
    expect(called("submit")).toEqual([{ text: "open mail" }]);
    expect(await screen.findByRole("alert")).toHaveTextContent("Please read it first.");
    await userEvent.click(screen.getByRole("button", { name: "Open settings" }));
    expect(called("open_settings")).toHaveLength(1);
  });

  it("always shows Stop, and it works while an approval is open", async () => {
    start(base);
    render(<Bar />);
    expect(await screen.findByRole("button", { name: "Stop" })).toBeDisabled();
    await send({ type: "state_changed", from: "thinking", to: "needs_approval" }, approval);
    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(called("stop")).toHaveLength(1);
  });

  it("gives no button of an approval the focus", async () => {
    start(base);
    render(<Bar />);
    await send({ type: "state_changed", from: "thinking", to: "needs_approval" }, approval);
    const card = screen.getByRole("alertdialog");
    expect(card).toHaveTextContent("slack.exe");
    expect(card.contains(document.activeElement)).toBe(false);
    await userEvent.keyboard("{Enter} ");
    expect(called("decide")).toHaveLength(0);
  });

  it("sends an edited text exactly once", async () => {
    start(base);
    render(<Bar />);
    await send({ type: "state_changed", from: "thinking", to: "needs_approval" }, approval);
    await userEvent.click(screen.getByRole("button", { name: "Edit" }));
    const field = screen.getByLabelText("Text");
    await userEvent.clear(field);
    await userEvent.type(field, "bye");
    await userEvent.dblClick(screen.getByRole("button", { name: "Use this text" }));
    expect(called("decide")).toEqual([{ id: "7", decision: { choice: "edit", text: "bye" } }]);
  });

  it("offers Manage usage on a limit and says who has control", async () => {
    start(base);
    render(<Bar />);
    await screen.findByText("Using ChatGPT plan");
    await send(
      { type: "notice", text: "Your plan has no usage left.", help: "manage_usage" },
      { type: "state_changed", from: "thinking", to: "paused" },
    );
    const limit = screen.getByRole("alert");
    expect(limit).toHaveTextContent("Usage limit reached.");
    await userEvent.click(limit.querySelector("button") as HTMLButtonElement);
    expect(called("open_link")).toEqual([{ link: "manage_usage" }]);
    await send({ type: "state_changed", from: "thinking", to: "user_control" });
    expect(screen.getByRole("status")).toHaveTextContent(
      "You have control. Press Ctrl+Alt+Enter to continue",
    );
  });
});

describe("voice", () => {
  const speech = (state: object, model: object | null = null) => ({
    state: { status: "ready", listening: false, problem: null, download: null, ...state },
    model,
  });
  const on = (voice: object): Overview => ({
    ...base,
    settings: { ...base.settings, voice: { ...base.settings.voice, enabled: true, ...voice } },
  });

  it("shows clearly when the microphone is on, with the words", async () => {
    start(on({}), {}, { speech: speech({}) });
    render(<Bar />);
    const button = await screen.findByRole("button", { name: "Speak" });
    await userEvent.click(button);
    expect(called("toggle_microphone")).toHaveLength(1);
    // Only the real state of the microphone counts, not the click.
    expect(screen.getByRole("button", { name: "Speak" })).toBeTruthy();
    await act(() => emit("speech", speech({ listening: true }).state));
    expect(screen.getByRole("button", { name: /Microphone is on/ })).toHaveTextContent("On");
    expect(screen.getByRole("status")).toHaveTextContent("Listening");
    await send({ type: "transcript_partial", text: "click the" });
    expect(screen.getByText("click the")).toBeTruthy();
  });

  it("has no microphone button when voice is off", async () => {
    start(base, {}, { speech: speech({ status: "off" }) });
    render(<Bar />);
    await screen.findByText("Using ChatGPT plan");
    expect(screen.queryByRole("button", { name: "Speak" })).toBeNull();
  });

  it("reads replies only with a voice of this computer, and never hands-free", async () => {
    const said: string[] = [];
    const remote = { lang: "en-US", localService: false, name: "remote" };
    let voices = [remote];
    vi.stubGlobal(
      "SpeechSynthesisUtterance",
      class {
        voice = remote;
        lang = "";
        constructor(public text: string) {}
      },
    );
    vi.stubGlobal("speechSynthesis", {
      getVoices: () => voices,
      cancel: () => undefined,
      speak: (u: { text: string; voice: { name: string } }) =>
        said.push(`${u.voice.name}: ${u.text}`),
    });
    const done: EventKind[] = [
      { type: "state_changed", from: "thinking", to: "finished" },
      { type: "task_ended", status: "done", summary: "Sent.", evidence: "" },
    ];
    const show = async (voice: object) => {
      start(on({ spoken_replies: true, ...voice }), {}, { speech: speech({}) });
      const { unmount } = render(<Bar />);
      await screen.findByRole("button", { name: "Speak" });
      seq = 0;
      await send(...done);
      unmount();
    };
    await show({});
    expect(said).toEqual([]);
    voices = [remote, { lang: "en-GB", localService: true, name: "local" }];
    await show({ hands_free: true });
    expect(said).toEqual([]);
    await show({});
    expect(said).toEqual(["local: Sent."]);
    vi.unstubAllGlobals();
  });

  it("downloads only after a click that names the size", async () => {
    const model = {
      name: "Nemotron",
      license: "X",
      bytes: 475_273_363,
      installed: false,
      experimental: false,
    };
    start(
      on({}),
      {},
      { speech: speech({ status: "needs_model" }, model), microphones: ["USB mic"] },
    );
    render(<SettingsWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Voice" }));
    const button = await screen.findByRole("button", { name: "Download 475 MB" });
    expect(called("download_speech_model")).toHaveLength(0);
    await userEvent.click(button);
    expect(called("download_speech_model")).toHaveLength(1);
    await act(() =>
      emit(
        "speech",
        speech({ status: "needs_model", download: { done: 1e8, total: 475_273_363 } }).state,
      ),
    );
    expect(screen.getByRole("progressbar", { name: "Download" })).toHaveAttribute(
      "value",
      "100000000",
    );
    expect(screen.getByRole("option", { name: "USB mic" })).toBeTruthy();
  });
});

describe("settings", () => {
  it("shows nothing else before the user agrees", async () => {
    start({ ...base, settings: { ...base.settings, privacy_accepted: false } });
    render(<SettingsWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "I understand, continue" }));
    expect(called("save_settings")).toMatchObject([{ settings: { privacy_accepted: true } }]);
    expect(screen.queryByRole("navigation")).toBeNull();
  });

  it("uses the approved button to sign in and explains the plan once", async () => {
    start({ ...base, account: { ...base.account!, signed_in: false } });
    mockIPC(
      (command) =>
        ({ overview: { ...base, account: null }, speech: noSpeech, sign_in: true })[command],
      { shouldMockEvents: true },
    );
    render(<SettingsWindow />);
    const button = await screen.findByRole("button", { name: "Continue with ChatGPT" });
    expect(button).toHaveAttribute("data-oai-siwc-button", "");
    await userEvent.click(button);
    expect(await screen.findByText("You're using your ChatGPT plan")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Got it" })).toBeTruthy();
  });

  it("goes back to the old value when a change is refused", async () => {
    start(base, { save_settings: { code: "settings", text: "Stop: add Ctrl." } });
    render(<SettingsWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "Shortcuts" }));
    const field = screen.getByLabelText("Stop the agent");
    await userEvent.clear(field);
    await userEvent.type(field, "s{Tab}");
    expect(await screen.findByRole("alert")).toHaveTextContent("Stop: add Ctrl.");
    await waitFor(() => expect(field).toHaveValue("ctrl+alt+backspace"));
  });

  it("removes a rule", async () => {
    start(base);
    render(<SettingsWindow />);
    await userEvent.click(await screen.findByRole("button", { name: "App rules" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove the rule for excel.exe" }));
    expect(called("save_settings")).toMatchObject([{ settings: { app_rules: {} } }]);
  });
});

describe("overlay", () => {
  const id = { response: "r", call: "c", index: 0 };
  const planned: EventKind = {
    type: "action_planned",
    id,
    op: "click",
    label: "",
    private_label: "",
    target: { x: 1, y: 2, w: 3, h: 4 },
  };
  const wrap = (...kinds: EventKind[]) =>
    kinds.map((kind, i): AgentEvent => ({ seq: i, task: "t", at_ms: 0, kind }));

  it("shows a target from the plan until the action ends", () => {
    const shown = targetAfter(null, wrap(planned, { type: "action_started", id }));
    expect(shown).toMatchObject({ area: { x: 1 }, pressed: true });
    expect(
      targetAfter(shown, wrap({ type: "action_ended", id, outcome: { result: "sent" }, ms: 1 })),
    ).toBeNull();
    expect(targetAfter(shown, wrap({ type: "stopped", by: "button", ms_to_halt: 0 }))).toBeNull();
    expect(targetAfter(shown, wrap({ type: "user_took_over" }))).toBeNull();
  });
});
