import { useState } from "react";
import { api, asProblem } from "./api";
import { ChatGptButton } from "./ChatGptButton";
import { Choice, Text, type Save } from "./Settings";
import type { Overview, ProviderChoice } from "./types";

type Kind = ProviderChoice["kind"];

export function Account({ overview, save }: { overview: Overview; save: Save }) {
  const { provider, limits } = overview.settings;
  const [baseUrl, setBaseUrl] = useState("http://localhost:11434/v1");
  const choose = (kind: Kind) =>
    void save({
      provider: kind === "open_ai_compatible" ? { kind, base_url: baseUrl } : { kind },
    });
  return (
    <>
      <Choice<Kind>
        label="Pay for requests with"
        hint="This never changes by itself. If one way stops working, the agent stops and asks you."
        value={provider.kind}
        options={[
          ["chat_gpt_plan", "Use your ChatGPT plan"],
          ["open_ai_key", "Your OpenAI API key"],
          ["open_ai_compatible", "Your own server, OpenAI-compatible"],
        ]}
        onChange={choose}
      />
      {provider.kind === "chat_gpt_plan" && <Plan overview={overview} />}
      {provider.kind === "open_ai_compatible" && (
        <Text
          label="Address of the server"
          type="url"
          value={provider.base_url}
          save={async (base_url) => {
            const saved = await save({ provider: { kind: "open_ai_compatible", base_url } });
            if (saved) setBaseUrl(base_url);
            return saved;
          }}
        />
      )}
      {provider.kind !== "chat_gpt_plan" && <Key overview={overview} />}
      {provider.kind === "open_ai_key" && (
        <Text
          label="Stop at this much per day, in US dollars"
          hint={
            overview.spent_today_usd === null
              ? "Leave it empty for no cap."
              : `About $${overview.spent_today_usd.toFixed(2)} so far today. This is an estimate.`
          }
          value={limits.daily_usd === null ? "" : String(limits.daily_usd)}
          save={(v) =>
            save({ limits: { ...limits, daily_usd: v.trim() === "" ? null : Number(v) || 0 } })
          }
        />
      )}
    </>
  );
}

export function Plan({ overview }: { overview: Overview }) {
  const [message, setMessage] = useState<string | null>(null);
  const [welcome, setWelcome] = useState(false);
  const { account } = overview;

  const signIn = async (newAccount: boolean) => {
    setMessage(null);
    try {
      setWelcome(await api.signIn(newAccount));
    } catch (e) {
      const problem = asProblem(e);
      if (problem.code !== "cancelled") setMessage(problem.text);
    }
  };
  const signOut = async () => {
    try {
      const result = await api.signOut();
      setMessage(
        result === "not_confirmed"
          ? "You are signed out here, but OpenAI did not confirm it. To be sure, disconnect Updraft in your ChatGPT settings."
          : "You are signed out.",
      );
    } catch (e) {
      setMessage(asProblem(e).text);
    }
  };

  return (
    <section className="card">
      {welcome && <Welcome close={() => setWelcome(false)} />}
      {account?.signed_in ? (
        <>
          <p>
            Signed in as <strong>{account.account?.email ?? "your ChatGPT account"}</strong>.
            {!account.plan_usage && " This app may not use your plan yet."}
          </p>
          <div className="buttons">
            <button type="button" onClick={() => void api.openLink("manage_usage")}>
              Manage usage
            </button>
            {!account.plan_usage && (
              <button type="button" onClick={() => void signIn(false)}>
                Allow plan usage
              </button>
            )}
            <button type="button" onClick={() => void signIn(true)}>
              Use another account
            </button>
            <button type="button" onClick={() => void signOut()}>
              Sign out
            </button>
          </div>
        </>
      ) : overview.signing_in ? (
        <>
          <p>Finish signing in in your browser. This page updates by itself.</p>
          <button type="button" onClick={() => void api.cancelSignIn()}>
            Cancel
          </button>
        </>
      ) : (
        <ChatGptButton onClick={() => void signIn(false)} />
      )}
      {account?.protection === "plain_file" && (
        <p className="hint">
          This system has no keyring, so your session is in a file that only you can read, but it is
          not encrypted.
        </p>
      )}
      {message && <p role="status">{message}</p>}
    </section>
  );
}

/** Wording from https://developers.openai.com/siwc/ui-ux-guidelines. Shown once
 * per account. */
function Welcome({ close }: { close: () => void }) {
  return (
    <dialog
      ref={(d) => {
        if (d && !d.open) d.showModal();
      }}
      onClose={close}
      aria-labelledby="welcome"
    >
      <h3 id="welcome">You&apos;re using your ChatGPT plan</h3>
      <p>
        Eligible requests from Updraft use your ChatGPT plan. You can manage usage in your ChatGPT
        settings. Updraft adds no charge.
      </p>
      <form method="dialog">
        <button type="submit" className="primary">
          Got it
        </button>
      </form>
    </dialog>
  );
}

function Key({ overview }: { overview: Overview }) {
  const [key, setKey] = useState("");
  const [message, setMessage] = useState<string | null>(null);
  const run = async (what: Promise<void>, done: string) => {
    try {
      await what;
      setKey("");
      setMessage(done);
    } catch (e) {
      setMessage(asProblem(e).text);
    }
  };
  const official = overview.settings.provider.kind === "open_ai_key";
  return (
    <section className="card">
      <form
        className="inline"
        onSubmit={(e) => {
          e.preventDefault();
          void run(api.saveKey(key), "The key is saved.");
        }}
      >
        <label>
          {overview.has_key ? "Replace the API key" : "API key"}
          <input
            type="password"
            value={key}
            onChange={(e) => setKey(e.target.value)}
            autoComplete="off"
          />
        </label>
        <button type="submit" disabled={!key.trim()}>
          Save
        </button>
      </form>
      <p className="hint">
        {overview.has_key
          ? "A key is saved. It is encrypted by your system where possible, and never shown again."
          : official
            ? "Requests with a key are billed to your OpenAI API account."
            : "Many local servers do not need a key."}
      </p>
      <div className="buttons">
        {official && (
          <button type="button" onClick={() => void api.openLink("api_keys")}>
            Get a key
          </button>
        )}
        {overview.has_key && (
          <button type="button" onClick={() => void run(api.deleteKey(), "The key is deleted.")}>
            Delete the key
          </button>
        )}
      </div>
      {message && <p role="status">{message}</p>}
    </section>
  );
}
