import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { Approval } from "./Approval";
import { api, asProblem, onEvents, useListener, useOverview, useSpeech } from "./api";
import { Icon } from "./Icon";
import { Timeline } from "./Timeline";
import type { AgentEvent, Help, Overview, Problem, State } from "./types";
import { apply, emptyView, isBusy, prettyKeys, stateText } from "./view";
import { VoiceSetup } from "./VoiceSetup";

const stateIcon: Record<State, string> = {
  idle: "logo",
  listening: "logo",
  thinking: "model",
  acting: "click",
  verifying: "hover",
  waiting_for_app: "wait",
  needs_approval: "hand",
  user_control: "person",
  paused: "wait",
  finished: "check",
  failed: "cross",
};

const billing = {
  chat_gpt_plan: "Using ChatGPT plan",
  api_key: "Using your API key",
  local: "Using a model on this computer",
};

export function Bar() {
  const overview = useOverview();
  const speech = useSpeech();
  const [view, setView] = useState(emptyView);
  const [text, setText] = useState("");
  const [open, setOpen] = useState(true);
  const [problem, setProblem] = useState<Problem | null>(null);
  /** The desktop asks the user for the permission. */
  const [asking, setAsking] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const root = useRef<HTMLDivElement>(null);

  onEvents(useCallback((events: AgentEvent[]) => setView((v) => apply(v, events)), []));
  useListener(
    "focus-input",
    useCallback(() => input.current?.focus(), []),
  );
  useLayoutEffect(() => {
    if (!root.current) return;
    const watch = new ResizeObserver(([entry]) => {
      const height = entry?.borderBoxSize[0]?.blockSize;
      if (height) api.resizeBar(Math.ceil(height)).catch(console.error);
    });
    watch.observe(root.current);
    return () => watch.disconnect();
  }, []);
  useEffect(() => {
    if (view.state !== "idle") setProblem(null);
  }, [view.state]);

  useListener("refused", setProblem as (problem: Problem) => void);
  useListener("asking", setAsking as (asking: boolean) => void);
  /** The microphone was clicked, but voice was never set up. */
  const [setup, setSetup] = useState(false);

  const run = (what: Promise<unknown>) => {
    setProblem(null);
    what.catch((e: unknown) => setProblem(asProblem(e)));
  };
  const submit = (words: string) => {
    if (!words.trim()) return;
    setText("");
    run(api.submit(words));
  };
  const stop = () => run(api.stop());
  const busy = isBusy(view.state);
  // Wherever the focus is, because this also turns the microphone off.
  useEffect(() => {
    const close = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !busy) api.dismiss().catch(console.error);
    };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [busy]);
  const shortcuts = overview?.settings.shortcuts;
  const listening = speech?.listening ?? false;
  const speaking = speech?.speaking ?? false;
  const status = busy
    ? stateText(view, shortcuts?.resume ?? "")
    : speaking
      ? listening
        ? "Speaking. Talk to interrupt"
        : "Speaking"
      : listening
        ? "Listening"
        : stateText(view, shortcuts?.resume ?? "");
  const waitsForUser = view.state === "user_control" || view.state === "paused";

  return (
    <div className="bar" ref={root}>
      <header
        onPointerDown={(e) => {
          if (e.button !== 0 || (e.target as Element).closest("button, input")) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          const [x, y] = [e.clientX, e.clientY];
          const move = async () => {
            if (await api.dragBar(x, y)) return;
            await getCurrentWindow().startDragging();
            await api.keepBarPosition();
          };
          move().catch(console.error);
        }}
        // Comes only where the app moves the bar itself.
        onLostPointerCapture={() => void api.keepBarPosition().catch(console.error)}
      >
        <span className={`state ${view.state}`}>
          <Icon name={stateIcon[view.state]} />
        </span>
        <div className="status" role="status" aria-live="polite">
          <strong>{status}</strong>
          {busy && view.say && <span className="say">{view.say}</span>}
        </div>
        {waitsForUser && (
          <button type="button" className="primary" onClick={() => run(api.resume())}>
            Continue
          </button>
        )}
        {speech && (
          <button
            type="button"
            className={listening ? "mic on" : "quiet mic"}
            aria-pressed={listening}
            aria-label={listening ? "Microphone is on. Turn it off" : "Speak"}
            title={
              speech.status === "ready"
                ? `Or hold ${prettyKeys(shortcuts?.push_to_talk ?? "")}`
                : "Talk instead of typing"
            }
            onClick={() => {
              if (speech.status === "ready") run(api.toggleMicrophone());
              else setSetup(true);
            }}
          >
            <Icon name={listening ? "mic" : "mic_off"} />
            {listening && "On"}
          </button>
        )}
        {view.rows.length > 0 && (
          <button
            type="button"
            className="quiet"
            aria-expanded={open}
            aria-label={open ? "Hide the steps" : "Show the steps"}
            onClick={() => setOpen(!open)}
          >
            <Icon name={open ? "up" : "down"} />
          </button>
        )}
        <button
          type="button"
          className="quiet"
          aria-label="Settings"
          onClick={() => run(api.openSettings())}
        >
          <Icon name="settings" />
        </button>
        <button type="button" className="stop" onClick={stop} disabled={!busy && !speaking}>
          <Icon name="stop" />
          Stop
        </button>
      </header>

      <form
        onSubmit={(e) => {
          e.preventDefault();
          submit(text);
        }}
      >
        <input
          ref={input}
          value={text}
          onChange={(e) => setText(e.target.value)}
          // The bar does not take the focus by itself, so ask for it.
          onPointerDown={() => run(api.focusBar())}
          aria-label="Your request"
          placeholder={busy ? "Change something, or add to it" : "What should I do?"}
          maxLength={8000}
          autoComplete="off"
          spellCheck={false}
        />
      </form>

      {listening && (
        <p className="heard" aria-live="off">
          {view.transcript || "Say what to do."}
        </p>
      )}
      {!listening && view.transcript && busy && <p className="heard">“{view.transcript}”</p>}
      {speech && (setup || speech.download) && (
        <VoiceSetup speech={speech} close={() => setSetup(false)} />
      )}
      {speech?.problem && <NoticeLine text={speech.problem} help="settings" />}
      {asking && (
        <NoticeLine text="Your desktop now asks whether Updraft may see the screen and use the mouse and the keyboard. Allow it to go on. You are asked only once, and you can take it back in the system settings." />
      )}
      {problem && <ProblemLine problem={problem} />}
      {view.notice && <NoticeLine text={view.notice.text} help={view.notice.help} />}
      {view.approval && (
        <Approval
          key={view.approval.id}
          request={view.approval}
          answer={(decision) => view.approval && run(api.decide(view.approval.id, decision))}
        />
      )}
      {view.question && (
        <section className="question">
          <p>{view.question.question}</p>
          <div className="buttons">
            {view.question.options.map((option) => (
              <button type="button" key={option} onClick={() => submit(option)}>
                {option}
              </button>
            ))}
          </div>
        </section>
      )}
      {open && view.rows.length > 0 && <Timeline rows={view.rows} />}
      {view.result && view.result.status !== "stopped" && (
        <section className={`result ${view.result.status}`}>
          <p>{view.result.summary}</p>
          {view.result.evidence && <p className="note">{view.result.evidence}</p>}
        </section>
      )}
      {overview && <Footer overview={overview} request={view.request} />}
    </div>
  );
}

function Footer({
  overview,
  request,
}: {
  overview: Overview;
  request: ReturnType<typeof apply>["request"];
}) {
  const kind = overview.settings.provider.kind;
  const plan = kind === "chat_gpt_plan";
  const ready = plan ? overview.account?.signed_in : kind !== "open_ai_key" || overview.has_key;
  const usual = plan
    ? billing.chat_gpt_plan
    : kind === "open_ai_key"
      ? billing.api_key
      : "Using your own server";
  return (
    <footer>
      {overview.demo && <span className="demo">Demo: nothing here is real</span>}
      <span>{request ? billing[request.billing] : ready ? usual : "Not signed in"}</span>
      {plan && ready && (
        <button type="button" className="link" onClick={() => void api.openLink("manage_usage")}>
          Manage usage
        </button>
      )}
      {request && (
        <span className="sent-to">
          {request.model} got {request.image ? "text and an image" : "text only"}
        </span>
      )}
      <span className="keys">
        Stop: Esc twice, or {prettyKeys(overview.settings.shortcuts.stop)}
      </span>
    </footer>
  );
}

function ProblemLine({ problem }: { problem: Problem }) {
  const help: Record<string, Help> = { sign_in: "sign_in", no_plan_usage: "sign_in" };
  const needsSettings = ["consent", "settings", "api_key", "models", "provider", "unsupported"];
  return (
    <NoticeLine
      text={problem.text}
      help={help[problem.code] ?? (needsSettings.includes(problem.code) ? "settings" : null)}
    />
  );
}

function NoticeLine({ text, help }: { text: string; help?: Help | null }) {
  return (
    <section className="notice" role="alert">
      <p>
        {help === "manage_usage" && <strong>Usage limit reached. </strong>}
        {text}
      </p>
      {help === "manage_usage" && (
        <button type="button" className="primary" onClick={() => void api.openLink("manage_usage")}>
          Manage usage
        </button>
      )}
      {(help === "sign_in" || help === "settings") && (
        <button type="button" className="primary" onClick={() => void api.openSettings()}>
          {help === "sign_in" ? "Sign in" : "Open settings"}
        </button>
      )}
    </section>
  );
}
