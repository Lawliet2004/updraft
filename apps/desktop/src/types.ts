// The JSON that the Rust core sends. `fixtures/events.json` is written by a
// Rust test and read by ours, which keeps the two in step.

export type State =
  | "idle"
  | "listening"
  | "thinking"
  | "acting"
  | "verifying"
  | "waiting_for_app"
  | "needs_approval"
  | "user_control"
  | "paused"
  | "finished"
  | "failed";

export interface ActionId {
  response: string;
  call: string;
  index: number;
}

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export type Outcome =
  | { result: "done" }
  | { result: "sent" }
  | { result: "failed"; reason: string }
  | { result: "cancelled" };

export type Status = "done" | "partly_done" | "could_not_do" | "stopped";
export type Help = "manage_usage" | "sign_in" | "settings";
export type Billing = "chat_gpt_plan" | "api_key" | "local";

export interface ApprovalRequest {
  id: string;
  title: string;
  reason: string;
  app: string;
  details: [string, string][];
  editable_text: string | null;
}

export type Decision =
  { choice: "approve" } | { choice: "edit"; text: string } | { choice: "cancel" };

export type EventKind =
  | { type: "state_changed"; from: State; to: State }
  | { type: "transcript_partial"; text: string }
  | { type: "transcript_final"; text: string }
  | { type: "snapshot_taken"; id: string; elements: number; image: boolean; ms: number }
  | { type: "model_request"; model: string; tier: number; billing: Billing; image: boolean }
  | { type: "model_first_token"; ms: number }
  | { type: "model_usage"; model: string; input: number; cached: number; output: number }
  | { type: "say"; text: string }
  | {
      type: "action_planned";
      id: ActionId;
      op: string;
      label: string;
      private_label: string;
      target: Rect | null;
    }
  | { type: "action_started"; id: ActionId }
  | { type: "action_ended"; id: ActionId; outcome: Outcome; ms: number }
  | { type: "checked"; actions: ActionId[]; passed: boolean | null; expected: string }
  | { type: "waiting_for_app"; app: string }
  | { type: "bar_in_the_way"; area: Rect }
  | {
      type: "annotated";
      id: ActionId;
      shape: string;
      element: string | null;
      area: Rect;
      text: string | null;
    }
  | { type: "annotations_cleared" }
  | { type: "approval_asked"; request: ApprovalRequest }
  | { type: "approval_answered"; id: string; decision: Decision }
  | { type: "question_asked"; question: string; options: string[] }
  | { type: "escalated"; reason: string }
  | { type: "user_took_over" }
  | { type: "stopped"; by: string; ms_to_halt: number }
  | { type: "notice"; text: string; help: Help | null }
  | { type: "task_ended"; status: Status; summary: string; evidence: string };

export interface AgentEvent {
  seq: number;
  task: string | null;
  at_ms: number;
  kind: EventKind;
}

export interface Mark {
  id: string;
  shape: string;
  text: string | null;
  area: Rect;
}

export type AppRule = "allow" | "ask_every_time" | "never";

export type ProviderChoice =
  | { kind: "chat_gpt_plan" }
  | { kind: "open_ai_key" }
  | { kind: "open_ai_compatible"; base_url: string };

export type ModelChoice =
  { kind: "automatic" } | { kind: "fast" } | { kind: "best" } | { kind: "specific"; slug: string };

export interface Settings {
  provider: ProviderChoice;
  model: ModelChoice;
  speed: "deliberate" | "balanced" | "fast";
  shortcuts: { open: string; stop: string; resume: string; push_to_talk: string };
  voice: {
    enabled: boolean;
    hands_free: boolean;
    microphone: string | null;
    language: string;
    spoken_replies: boolean;
  };
  app_rules: Record<string, AppRule>;
  custom_instructions: string;
  overlay: {
    position: [number, number] | null;
    scale: number;
    theme: "system" | "light" | "dark";
  };
  limits: { model_calls_per_task: number; minutes_per_task: number; daily_usd: number | null };
  history: boolean;
  privacy_accepted: boolean;
}

export interface SessionStatus {
  account: { email?: string | null; sub: string } | null;
  signed_in: boolean;
  plan_usage: boolean;
  expires_in_secs: number | null;
  protection: string;
}

export interface Overview {
  version: string;
  demo: boolean;
  state: State;
  settings: Settings;
  settings_problem: string | null;
  host_problem: string | null;
  account: SessionStatus | null;
  signing_in: boolean;
  has_key: boolean;
  models: { slug: string; display_name: string }[];
  models_problem: string | null;
  spent_today_usd: number | null;
  taken_shortcuts: string[];
}

export interface HistoryEntry {
  ended_at: number;
  status: Status;
  steps: { label: string; outcome: Outcome | null; ms: number }[];
  models: string[];
}

export interface SpeechState {
  status: "off" | "needs_model" | "loading" | "ready" | "failed";
  /** True exactly while the microphone is open. */
  listening: boolean;
  /** A reply is being read out. */
  speaking: boolean;
  problem: string | null;
  download: { done: number; total: number } | null;
}
export interface SpeechPart {
  name: string;
  license: string;
  bytes: number;
  installed: boolean;
}
export interface SpeechModel {
  /** Understands what is said. */
  listens: SpeechPart;
  /** Reads replies out. Not every language has one. */
  speaks: SpeechPart | null;
  experimental: boolean;
}

export interface Problem {
  code: string;
  text: string;
}
