// Turns the stream of real events into what is shown. The interface never adds
// a step, a result or a progress value of its own.

import type { ActionId, AgentEvent, ApprovalRequest, Billing, Help, State, Status } from "./types";

export type RowStatus =
  | "planned"
  | "running"
  /** Input was sent. Nobody has looked at the result yet. */
  | "sent"
  /** The app looked, and the expected result is there. */
  | "done"
  /** The app looked, and the expected result is not there. */
  | "unconfirmed"
  | "failed"
  | "cancelled"
  | "info";

export interface Row {
  key: string;
  icon: string;
  label: string;
  status: RowStatus;
  ms: number | null;
  note: string | null;
}

export interface View {
  seq: number;
  task: string | null;
  state: State;
  say: string | null;
  transcript: string | null;
  rows: Row[];
  approval: ApprovalRequest | null;
  question: { question: string; options: string[] } | null;
  notice: { text: string; help: Help | null } | null;
  waitingFor: string | null;
  request: { model: string; billing: Billing; image: boolean } | null;
  result: { status: Status; summary: string; evidence: string } | null;
}

export const emptyView: View = {
  seq: -1,
  task: null,
  state: "idle",
  say: null,
  transcript: null,
  rows: [],
  approval: null,
  question: null,
  notice: null,
  waitingFor: null,
  request: null,
  result: null,
};

const keyOf = (id: ActionId) => `${id.response}/${id.call}/${id.index}`;

const isOpen = (status: RowStatus) => status === "planned" || status === "running";

/** Whatever was still open when the user stepped in did not finish. */
const cancelOpen = (rows: Row[]) =>
  rows.map((r) => (isOpen(r.status) ? { ...r, status: "cancelled" as const } : r));

export function apply(view: View, events: AgentEvent[]): View {
  return events.reduce(step, view);
}

function step(before: View, event: AgentEvent): View {
  if (event.seq <= before.seq) return before;
  let v: View = { ...before, seq: event.seq };
  if (before.seq >= 0 && event.seq > before.seq + 1) {
    v.rows = [
      ...v.rows,
      info(`gap-${event.seq}`, "warning", "Some steps are missing from this list"),
    ];
  }
  if (event.task !== null && event.task !== v.task) {
    v = { ...emptyView, seq: v.seq, state: v.state, transcript: v.transcript, task: event.task };
  }
  const e = event.kind;
  const change = (id: ActionId, how: (row: Row) => Row) => {
    const key = keyOf(id);
    v.rows = v.rows.map((r) => (r.key === key ? how(r) : r));
  };
  switch (e.type) {
    case "state_changed":
      v.state = e.to;
      if (e.to !== "waiting_for_app") v.waitingFor = null;
      if (e.to !== "needs_approval") v.approval = null;
      if (e.to !== "paused") {
        v.question = null;
        v.notice = null;
      }
      break;
    case "transcript_partial":
    case "transcript_final":
      v.transcript = e.text;
      break;
    case "model_request":
      v.request = { model: e.model, billing: e.billing, image: e.image };
      break;
    case "say":
      v.say = e.text;
      break;
    case "action_planned":
      v.rows = [
        ...v.rows,
        { key: keyOf(e.id), icon: e.op, label: e.label, status: "planned", ms: null, note: null },
      ];
      break;
    case "action_started":
      change(e.id, (r) => ({ ...r, status: "running" }));
      break;
    case "action_ended": {
      const { outcome, ms } = e;
      change(e.id, (r) => ({
        ...r,
        status: outcome.result,
        ms: outcome.result === "cancelled" ? null : ms,
        note: outcome.result === "failed" ? outcome.reason : null,
      }));
      break;
    }
    case "checked": {
      const keys = new Set(e.actions.map(keyOf));
      if (e.passed === true) {
        v.rows = v.rows.map((r) =>
          keys.has(r.key) && r.status === "sent" ? { ...r, status: "done" } : r,
        );
      } else if (e.passed === false) {
        const last = e.actions.at(-1);
        if (last) {
          change(last, (r) =>
            r.status === "sent"
              ? { ...r, status: "unconfirmed", note: `Not seen afterwards: ${e.expected}` }
              : r,
          );
        }
      }
      break;
    }
    case "waiting_for_app":
      v.waitingFor = e.app;
      break;
    case "approval_asked":
      v.approval = e.request;
      break;
    case "approval_answered": {
      v.approval = null;
      const text = { approve: "You approved", edit: "You changed the text", cancel: "You said no" };
      v.rows = [...v.rows, info(`answer-${event.seq}`, "person", text[e.decision.choice])];
      break;
    }
    case "question_asked":
      v.question = { question: e.question, options: e.options };
      break;
    case "escalated":
      v.rows = [
        ...v.rows,
        info(`model-${event.seq}`, "model", `Switched to the stronger model: ${e.reason}`),
      ];
      break;
    case "user_took_over":
      v.rows = [...cancelOpen(v.rows), info(`user-${event.seq}`, "person", "You took control")];
      break;
    case "stopped":
      v.rows = [...cancelOpen(v.rows), info(`stop-${event.seq}`, "stop", "Stopped")];
      break;
    case "notice":
      v.notice = { text: e.text, help: e.help };
      break;
    case "task_ended":
      v.rows = cancelOpen(v.rows);
      v.result = { status: e.status, summary: e.summary, evidence: e.evidence };
      break;
    case "snapshot_taken":
    case "model_first_token":
    case "model_usage":
    case "annotated":
    case "annotations_cleared":
    case "bar_in_the_way":
      break;
    default: {
      // Fails to compile when a new kind of event is not handled above.
      const unknown: never = e;
      console.warn("unknown event", unknown);
    }
  }
  return v;
}

const info = (key: string, icon: string, label: string): Row => ({
  key,
  icon,
  label,
  status: "info",
  ms: null,
  note: null,
});

export const isBusy = (state: State) =>
  !["idle", "listening", "finished", "failed"].includes(state);

/** `ctrl+alt+space` as people read it. */
export const prettyKeys = (keys: string) =>
  keys
    .split("+")
    .map((k) => k.charAt(0).toUpperCase() + k.slice(1))
    .join("+");

export function stateText(view: View, resumeKeys: string): string {
  switch (view.state) {
    case "idle":
      return "Ready";
    case "listening":
      return "Listening";
    case "thinking":
      return "Thinking";
    case "acting":
      return "Working";
    case "verifying":
      return "Checking the result";
    case "waiting_for_app":
      return view.waitingFor ? `Waiting for ${view.waitingFor}` : "Waiting for the app";
    case "needs_approval":
      return "Needs your approval";
    case "user_control":
      return `You have control. Press ${prettyKeys(resumeKeys)} to continue`;
    case "paused":
      return view.question ? "Has a question" : "Paused";
    case "finished":
      return view.result?.status === "partly_done" ? "Partly done" : "Done";
    case "failed":
      return "Could not do it";
  }
}
