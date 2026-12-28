import { useCallback, useEffect, useState } from "react";
import { api, asProblem, useSpeech } from "./api";
import { Check, Choice, type Save } from "./Settings";
import type { Overview, SpeechModel } from "./types";
import { prettyKeys } from "./view";

const megabytes = (bytes: number) => `${Math.round(bytes / 1_000_000)} MB`;

export function VoicePage({ overview, save }: { overview: Overview; save: Save }) {
  const { voice, shortcuts } = overview.settings;
  const speech = useSpeech();
  const [model, setModel] = useState<SpeechModel | null>(null);
  const [microphones, setMicrophones] = useState<string[]>([]);
  const [problem, setProblem] = useState<string | null>(null);

  const load = useCallback(() => {
    api
      .speech()
      .then((s) => setModel(s.model))
      .catch(console.error);
  }, []);
  // Another language can need another model.
  useEffect(load, [load, voice.language, speech?.status]);
  useEffect(() => {
    api.microphones().then(setMicrophones).catch(console.error);
  }, []);

  const change = (part: Partial<typeof voice>) => void save({ voice: { ...voice, ...part } });
  const run = (what: Promise<void>) => {
    setProblem(null);
    what.catch((e: unknown) => setProblem(asProblem(e).text)).finally(load);
  };
  const download = speech?.download;

  return (
    <>
      <p>
        Speech is turned into text on this computer. The sound is never sent or saved. Your words
        are then handled like a typed request.
      </p>
      <Check
        label="Use voice"
        hint={
          <>
            Hold <kbd>{prettyKeys(shortcuts.push_to_talk)}</kbd> while you speak, or click the
            microphone in the bar.
          </>
        }
        checked={voice.enabled}
        onChange={(enabled) => change({ enabled })}
      />
      <Choice
        label="Language"
        value={voice.language}
        options={[
          ["en", "English"],
          ["hi", "Hindi"],
          ["bn", "Bengali (experimental)"],
          ["auto", "Hindi and English mixed (experimental)"],
        ]}
        onChange={(language) => change({ language })}
      />
      {model && (
        <section className="card">
          <p>
            <strong>{model.name}</strong>, {megabytes(model.bytes)} to download, licence{" "}
            {model.license}.{model.experimental && " It makes many mistakes, so check its words."}
          </p>
          {download ? (
            <>
              <progress aria-label="Download" value={download.done} max={download.total} />
              <p className="hint">
                {megabytes(download.done)} of {megabytes(download.total)}
              </p>
              <button type="button" onClick={() => run(api.cancelSpeechDownload())}>
                Pause the download
              </button>
            </>
          ) : model.installed ? (
            <button type="button" onClick={() => run(api.removeSpeechModel())}>
              Remove it from this computer
            </button>
          ) : (
            <button
              type="button"
              className="primary"
              onClick={() => run(api.downloadSpeechModel())}
            >
              Download {megabytes(model.bytes)}
            </button>
          )}
          {speech?.status === "loading" && <p role="status">Loading the model.</p>}
          {(problem ?? speech?.problem) && <p role="alert">{problem ?? speech?.problem}</p>}
        </section>
      )}
      <Choice
        label="Microphone"
        value={voice.microphone ?? ""}
        options={[
          ["", "The one the system uses"],
          ...[...new Set([...microphones, ...(voice.microphone ? [voice.microphone] : [])])].map(
            (name): [string, string] => [name, name],
          ),
        ]}
        onChange={(name) => change({ microphone: name || null })}
      />
      <Check
        label="Hands-free"
        hint="The microphone stays on after you click it, until you click it again. Anyone in the room can then give commands."
        checked={voice.hands_free}
        onChange={(hands_free) => change({ hands_free })}
      />
      <Check
        label="Read replies out loud"
        hint={
          voice.hands_free
            ? "Not together with hands-free: the microphone would hear the reply."
            : "Only with a voice that is installed on this computer. Speaking stops it."
        }
        checked={voice.spoken_replies && !voice.hands_free}
        disabled={voice.hands_free}
        onChange={(spoken_replies) => change({ spoken_replies })}
      />
      <p className="hint">
        Saying “stop” stops a task, but it can be misheard. <kbd>Esc</kbd> twice always works. An
        approval can only be answered by clicking.
      </p>
    </>
  );
}
