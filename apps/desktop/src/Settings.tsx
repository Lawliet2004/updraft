import { useEffect, useId, useState, type ReactNode } from "react";
import { Account } from "./Account";
import { api, asProblem, useOverview } from "./api";
import { Guide } from "./Guide";
import { Icon } from "./Icon";
import { VoicePage } from "./VoicePage";
import type { AppRule, HistoryEntry, Overview, Problem, Settings } from "./types";
import { prettyKeys } from "./view";

const pages = {
  account: "Account",
  agent: "Agent",
  voice: "Voice",
  rules: "App rules",
  shortcuts: "Shortcuts",
  look: "Appearance",
  history: "History",
  about: "About",
} as const;
type Page = keyof typeof pages;

export type Save = (change: Partial<Settings>) => Promise<boolean>;

export function SettingsWindow() {
  const overview = useOverview();
  const [page, setPage] = useState<Page>("account");
  const [problem, setProblem] = useState<Problem | null>(null);
  if (!overview) return <main className="settings" aria-busy="true" />;

  const save: Save = async (change) => {
    setProblem(null);
    try {
      await api.saveSettings({ ...overview.settings, ...change });
      return true;
    } catch (e) {
      setProblem(asProblem(e));
      return false;
    }
  };
  if (!overview.settings.privacy_accepted) return <Guide overview={overview} save={save} />;

  return (
    <div className="settings">
      <nav aria-label="Settings">
        <h1>Updraft</h1>
        {(Object.keys(pages) as Page[]).map((name) => (
          <button
            type="button"
            key={name}
            aria-current={page === name ? "page" : undefined}
            onClick={() => {
              setPage(name);
              setProblem(null);
            }}
          >
            {pages[name]}
          </button>
        ))}
      </nav>
      <main>
        <h2>{pages[page]}</h2>
        <Warnings overview={overview} />
        {problem && (
          <p className="warning" role="alert">
            {problem.text}
          </p>
        )}
        {page === "account" && <Account overview={overview} save={save} />}
        {page === "agent" && (
          <AgentPage settings={overview.settings} overview={overview} save={save} />
        )}
        {page === "voice" && <VoicePage overview={overview} save={save} />}
        {page === "rules" && <Rules rules={overview.settings.app_rules} save={save} />}
        {page === "shortcuts" && <Shortcuts overview={overview} save={save} />}
        {page === "look" && <Look settings={overview.settings} save={save} />}
        {page === "history" && <History on={overview.settings.history} save={save} />}
        {page === "about" && <About overview={overview} />}
      </main>
    </div>
  );
}

export function Warnings({ overview }: { overview: Overview }) {
  return (
    <>
      {overview.host_problem && <p className="warning">{overview.host_problem}</p>}
      {overview.settings_problem && (
        <p className="warning">
          Your settings could not be read, so no task will run. When you save here, the damaged file
          is kept as settings.damaged.json. ({overview.settings_problem})
        </p>
      )}
    </>
  );
}

export function Choice<T extends string>({
  label,
  hint,
  value,
  options,
  onChange,
}: {
  label: string;
  hint?: string;
  value: T;
  options: [T, string][];
  onChange: (value: T) => void;
}) {
  const id = useId();
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <select id={id} value={value} onChange={(e) => onChange(e.target.value as T)}>
        {options.map(([v, text]) => (
          <option key={v} value={v}>
            {text}
          </option>
        ))}
      </select>
      {hint && <p className="hint">{hint}</p>}
    </div>
  );
}

export function Check({
  label,
  hint,
  checked,
  disabled,
  onChange,
}: {
  label: string;
  hint?: ReactNode;
  checked: boolean;
  disabled?: boolean;
  onChange: (on: boolean) => void;
}) {
  return (
    <div className="field">
      <label className="check">
        <input
          type="checkbox"
          checked={checked}
          disabled={disabled}
          onChange={(e) => onChange(e.target.checked)}
        />
        {label}
      </label>
      {hint && <p className="hint">{hint}</p>}
    </div>
  );
}

/** Saves when the user leaves the field, and goes back if that is refused. */
export function Text({
  label,
  hint,
  value,
  save,
  rows,
  type = "text",
}: {
  label: string;
  hint?: string;
  value: string;
  save: (value: string) => Promise<boolean>;
  rows?: number;
  type?: "text" | "number" | "url";
}) {
  const id = useId();
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const done = async () => {
    if (text !== value && !(await save(text))) setText(value);
  };
  const shared = { id, value: text, onBlur: () => void done(), spellCheck: rows !== undefined };
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      {rows ? (
        <textarea {...shared} rows={rows} onChange={(e) => setText(e.target.value)} />
      ) : (
        <input
          {...shared}
          type={type}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && void done()}
        />
      )}
      {hint && <p className="hint">{hint}</p>}
    </div>
  );
}

function AgentPage({
  settings,
  overview,
  save,
}: {
  settings: Settings;
  overview: Overview;
  save: Save;
}) {
  const { model, limits } = settings;
  const value = model.kind === "specific" ? `slug:${model.slug}` : model.kind;
  const known = overview.models.map((m): [string, string] => [`slug:${m.slug}`, m.display_name]);
  if (model.kind === "specific" && !known.some(([v]) => v === value)) {
    known.push([value, model.slug]);
  }
  const whole = (text: string) => Math.round(Number(text)) || 0;
  return (
    <>
      <Choice
        label="Model"
        hint="Automatic starts with the fast model and moves to the best one when a task needs it."
        value={value}
        options={[
          ["automatic", "Automatic"],
          ["fast", "Always the fast one"],
          ["best", "Always the best one"],
          ...known,
        ]}
        onChange={(v) =>
          void save({
            model: v.startsWith("slug:")
              ? { kind: "specific", slug: v.slice(5) }
              : { kind: v as "automatic" | "fast" | "best" },
          })
        }
      />
      {overview.models_problem && <p className="warning">{overview.models_problem}</p>}
      <Choice
        label="Action speed"
        hint="How long a target stays outlined before the agent uses it."
        value={settings.speed}
        options={[
          ["deliberate", "Deliberate, easy to follow"],
          ["balanced", "Balanced"],
          ["fast", "Fast, no extra wait"],
        ]}
        onChange={(speed) => void save({ speed })}
      />
      <Text
        label="Your instructions"
        hint="Style and preferences, for example which browser to use. They cannot switch off approvals."
        rows={5}
        value={settings.custom_instructions}
        save={(custom_instructions) => save({ custom_instructions })}
      />
      <Text
        label="Ask me after this many model calls in one task"
        type="number"
        value={String(limits.model_calls_per_task)}
        save={(v) => save({ limits: { ...limits, model_calls_per_task: whole(v) } })}
      />
      <Text
        label="Ask me after this many minutes in one task"
        type="number"
        value={String(limits.minutes_per_task)}
        save={(v) => save({ limits: { ...limits, minutes_per_task: whole(v) } })}
      />
    </>
  );
}

const rules: [AppRule, string][] = [
  ["allow", "Allow"],
  ["ask_every_time", "Ask every time"],
  ["never", "Never"],
];

function Rules({ rules: current, save }: { rules: Record<string, AppRule>; save: Save }) {
  const [name, setName] = useState("");
  const add = async () => {
    const key = name.trim().toLowerCase();
    if (key && (await save({ app_rules: { ...current, [key]: "ask_every_time" } }))) setName("");
  };
  return (
    <>
      <p>
        With <em>Never</em>, the agent cannot see the app or the site at all. Password managers and
        banking sites are set to <em>Never</em> unless you add them here.
      </p>
      <ul className="rules">
        {Object.entries(current).map(([app, rule]) => (
          <li key={app}>
            <Choice
              label={app}
              value={rule}
              options={rules}
              onChange={(r) => void save({ app_rules: { ...current, [app]: r } })}
            />
            <button
              type="button"
              className="quiet"
              aria-label={`Remove the rule for ${app}`}
              onClick={() => {
                const { [app]: _removed, ...rest } = current;
                void save({ app_rules: rest });
              }}
            >
              <Icon name="cross" />
            </button>
          </li>
        ))}
      </ul>
      <form
        className="inline"
        onSubmit={(e) => {
          e.preventDefault();
          void add();
        }}
      >
        <label>
          App or site
          <input
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="An app, like kate, or a site, like example.com"
          />
        </label>
        <button type="submit" disabled={!name.trim()}>
          Add a rule
        </button>
      </form>
    </>
  );
}

function Shortcuts({ overview, save }: { overview: Overview; save: Save }) {
  const { shortcuts } = overview.settings;
  const field = (name: keyof typeof shortcuts, label: string) => (
    <Text
      label={label}
      value={shortcuts[name]}
      save={(keys) => save({ shortcuts: { ...shortcuts, [name]: keys.trim().toLowerCase() } })}
    />
  );
  return (
    <>
      {overview.taken_shortcuts.length > 0 && (
        <p className="warning">
          Another program already uses {overview.taken_shortcuts.map(prettyKeys).join(" and ")}.
        </p>
      )}
      <p>
        Write them like <kbd>ctrl+alt+space</kbd>. Pressing Esc twice always stops the agent.
      </p>
      {field("open", "Open the bar")}
      {field("stop", "Stop the agent")}
      {field("resume", "Let the agent continue")}
      {field("push_to_talk", "Hold to talk")}
    </>
  );
}

function Look({ settings, save }: { settings: Settings; save: Save }) {
  const { overlay } = settings;
  return (
    <>
      <Choice
        label="Theme"
        value={overlay.theme}
        options={[
          ["system", "Same as the system"],
          ["light", "Light"],
          ["dark", "Dark"],
        ]}
        onChange={(theme) => void save({ overlay: { ...overlay, theme } })}
      />
      <Choice
        label="Size of the bar"
        value={String(overlay.scale)}
        options={["0.85", "1", "1.25", "1.5"].map((s) => [s, `${Math.round(Number(s) * 100)}%`])}
        onChange={(scale) => void save({ overlay: { ...overlay, scale: Number(scale) } })}
      />
      <div className="field">
        <span>Position of the bar</span>
        <button
          type="button"
          disabled={!overlay.position}
          onClick={() => void save({ overlay: { ...overlay, position: null } })}
        >
          Move it back to the top centre
        </button>
        <p className="hint">Drag the bar to move it.</p>
      </div>
    </>
  );
}

const ends = {
  done: "Done",
  partly_done: "Partly done",
  could_not_do: "Could not do it",
  stopped: "Stopped",
};

function History({ on, save }: { on: boolean; save: Save }) {
  const [entries, setEntries] = useState<HistoryEntry[]>([]);
  const load = () => void api.history().then(setEntries).catch(console.error);
  useEffect(load, []);
  return (
    <>
      <Check
        label="Keep a history of steps"
        hint="Only the names of steps are kept, on this computer. Your requests, typed text and screen content are not."
        checked={on}
        onChange={(history) => void save({ history })}
      />
      <button
        type="button"
        disabled={entries.length === 0}
        onClick={() => void api.clearHistory().then(load).catch(console.error)}
      >
        Clear the history
      </button>
      {entries.map((entry, i) => (
        <details key={`${entry.ended_at}-${i}`}>
          <summary>
            {new Date(entry.ended_at * 1000).toLocaleString()}: {ends[entry.status]},{" "}
            {entry.steps.length} {entry.steps.length === 1 ? "step" : "steps"}
          </summary>
          <ol>
            {entry.steps.map((s, j) => (
              <li key={j}>
                {s.label} ({s.outcome?.result ?? "not finished"})
              </li>
            ))}
          </ol>
        </details>
      ))}
    </>
  );
}

function About({ overview }: { overview: Overview }) {
  return (
    <>
      <p>
        Updraft {overview.version}. Open source under the Apache 2.0 licence. It is not made or
        endorsed by OpenAI. ChatGPT is a trademark of OpenAI.
      </p>
      <div className="buttons">
        <button type="button" onClick={() => void api.openLink("source")}>
          Source code
        </button>
        <button type="button" onClick={() => void api.quit()}>
          Quit Updraft
        </button>
      </div>
    </>
  );
}
