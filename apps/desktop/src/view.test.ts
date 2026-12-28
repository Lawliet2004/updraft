import { describe, expect, it } from "vitest";
import fixture from "./fixtures/events.json";
import type { ActionId, AgentEvent, EventKind } from "./types";
import { apply, emptyView, type View } from "./view";

const id = (index: number): ActionId => ({ response: "r", call: "c", index });
let seq = 0;
const events = (...kinds: EventKind[]): AgentEvent[] =>
  kinds.map((kind) => ({ seq: seq++, task: "t", at_ms: 0, kind }));
const plan = (index: number): EventKind => ({
  type: "action_planned",
  id: id(index),
  op: "click",
  label: `Step ${index}`,
  private_label: "",
  target: null,
});
const ended = (index: number): EventKind => ({
  type: "action_ended",
  id: id(index),
  outcome: { result: "sent" },
  ms: 5,
});
const run = (...kinds: EventKind[]) => {
  seq = 0;
  return apply(emptyView, events(...kinds));
};
const statuses = (view: View) => view.rows.map((r) => r.status);

describe("the view tells the truth", () => {
  it("knows every event that the core can send", () => {
    const view = apply(emptyView, fixture as unknown as AgentEvent[]);
    expect(view.seq).toBe(fixture.length - 1);
    expect(view.request?.billing).toBe("chat_gpt_plan");
    expect(view.result?.status).toBe("done");
    expect(view.rows[0]).toMatchObject({ label: 'Click "New mail"', status: "done", ms: 35 });
  });

  it("calls a step done only after it was checked", () => {
    expect(statuses(run(plan(0)))).toEqual(["planned"]);
    expect(statuses(run(plan(0), { type: "action_started", id: id(0) }))).toEqual(["running"]);
    expect(statuses(run(plan(0), ended(0)))).toEqual(["sent"]);
    const check = (passed: boolean | null): EventKind => ({
      type: "checked",
      actions: [id(0), id(1)],
      passed,
      expected: "x",
    });
    expect(statuses(run(plan(0), ended(0), plan(1), ended(1), check(null)))).toEqual([
      "sent",
      "sent",
    ]);
    expect(statuses(run(plan(0), ended(0), plan(1), ended(1), check(true)))).toEqual([
      "done",
      "done",
    ]);
    expect(statuses(run(plan(0), ended(0), plan(1), ended(1), check(false)))).toEqual([
      "sent",
      "unconfirmed",
    ]);
  });

  it("does not turn a finished task into finished steps", () => {
    const view = run(plan(0), ended(0), plan(1), {
      type: "task_ended",
      status: "done",
      summary: "All done",
      evidence: "",
    });
    expect(statuses(view)).toEqual(["sent", "cancelled"]);
  });

  it("cancels open steps when the user stops", () => {
    const view = run(plan(0), ended(0), plan(1), { type: "stopped", by: "button", ms_to_halt: 1 });
    expect(statuses(view)).toEqual(["sent", "cancelled", "info"]);
  });

  it("says so when events are missing, and ignores repeated ones", () => {
    const [a, b, c] = events(plan(7), plan(8), plan(9)) as [AgentEvent, AgentEvent, AgentEvent];
    const view = apply(emptyView, [a, c, b, c]);
    expect(view.rows.map((r) => r.label)).toEqual([
      "Step 7",
      "Some steps are missing from this list",
      "Step 9",
    ]);
  });

  it("starts empty for a new task", () => {
    const first = run(plan(0), ended(0));
    const next = apply(first, [{ seq: 99, task: "u", at_ms: 0, kind: plan(0) }]);
    expect(next.rows.filter((r) => r.icon === "click")).toHaveLength(1);
    expect(next.result).toBeNull();
  });

  it("closes an approval when the state moves on", () => {
    const asked = fixture.find((e) => e.kind.type === "approval_asked");
    const open = run(
      { type: "state_changed", from: "thinking", to: "needs_approval" },
      asked?.kind as EventKind,
    );
    expect(open.approval).not.toBeNull();
    const stopped = apply(open, [
      {
        seq: 50,
        task: "t",
        at_ms: 0,
        kind: { type: "state_changed", from: "needs_approval", to: "idle" },
      },
    ]);
    expect(stopped.approval).toBeNull();
  });
});
