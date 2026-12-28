import { useState } from "react";
import { Warnings, type Save } from "./Settings";
import type { Overview } from "./types";
import { prettyKeys } from "./view";

/** Shown until the user agrees. No task can run before that. */
export function Guide({ overview, save }: { overview: Overview; save: Save }) {
  const [saving, setSaving] = useState(false);
  const { shortcuts } = overview.settings;
  return (
    <main className="guide">
      <h1>Before you start</h1>
      <Warnings overview={overview} />
      <p className="lead">
        Updraft reads the window you work in and uses your mouse and keyboard. A language model
        decides each step, so some of what is on your screen has to leave this computer.
      </p>
      <div className="columns">
        <section>
          <h2>What is sent</h2>
          <ul>
            <li>Your request</li>
            <li>Names of buttons and text in the active window</li>
            <li>Sometimes a picture of that window, or of the whole screen</li>
          </ul>
          <p>
            It goes only to the provider that you choose: OpenAI, or your own server. Their rules
            for data apply. The bar shows what was sent, and to which model.
          </p>
        </section>
        <section>
          <h2>What is never sent</h2>
          <ul>
            <li>What is typed in password fields</li>
            <li>Password managers and banking sites, unless you allow them</li>
            <li>Usage statistics. Updraft collects none</li>
          </ul>
          <p>Updraft keeps a list of steps on this computer, without the text it typed.</p>
        </section>
        <section>
          <h2>You stay in charge</h2>
          <ul>
            <li>
              <kbd>Esc</kbd> twice, or <kbd>{prettyKeys(shortcuts.stop)}</kbd>, stops it at once
            </li>
            <li>Move the mouse and it lets go. It waits until you say continue</li>
            <li>It asks before it sends, buys, deletes or installs anything</li>
          </ul>
          <p>
            It can still make mistakes. Watch it, and do not leave it alone with something
            important.
          </p>
        </section>
      </div>
      <button
        type="button"
        className="primary large"
        disabled={saving}
        onClick={() => {
          setSaving(true);
          void save({ privacy_accepted: true }).finally(() => setSaving(false));
        }}
      >
        I understand, continue
      </button>
    </main>
  );
}
