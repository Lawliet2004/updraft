import { useState } from "react";
import type { ApprovalRequest, Decision } from "./types";

/** Shows exactly what will happen. It has no countdown, and no button has the
 * focus at first, so that a key pressed for another app approves nothing. */
export function Approval({
  request,
  answer,
}: {
  request: ApprovalRequest;
  answer: (decision: Decision) => void;
}) {
  const [text, setText] = useState<string | null>(null);
  const [answered, setAnswered] = useState(false);
  const send = (decision: Decision) => {
    setAnswered(true);
    answer(decision);
  };
  const editing = text !== null;
  return (
    <section className="approval" role="alertdialog" aria-labelledby="approval-title">
      <h2 id="approval-title">{request.title}</h2>
      <p>{request.reason}</p>
      <dl>
        <div>
          <dt>App</dt>
          <dd>{request.app}</dd>
        </div>
        {request.details
          .filter(([name]) => !(editing && name === "Text"))
          .map(([name, value], i) => (
            <div key={`${i}-${name}`}>
              <dt>{name}</dt>
              <dd>{value}</dd>
            </div>
          ))}
      </dl>
      {editing && (
        <label className="edit">
          Text
          <textarea value={text} rows={4} onChange={(e) => setText(e.target.value)} autoFocus />
        </label>
      )}
      <div className="buttons">
        <button type="button" disabled={answered} onClick={() => send({ choice: "cancel" })}>
          Cancel
        </button>
        {request.editable_text !== null && !editing && (
          <button type="button" disabled={answered} onClick={() => setText(request.editable_text)}>
            Edit
          </button>
        )}
        <button
          type="button"
          className="primary"
          disabled={answered}
          onClick={() => send(editing ? { choice: "edit", text } : { choice: "approve" })}
        >
          {editing ? "Use this text" : "Approve"}
        </button>
      </div>
    </section>
  );
}
