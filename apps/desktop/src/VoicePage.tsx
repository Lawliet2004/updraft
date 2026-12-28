import { useCallback, useEffect, useState } from "react";
import { api, asProblem, megabytes, useSpeech } from "./api";
import { Check, Choice, type Save } from "./Settings";
import type { Overview, SpeechModel } from "./types";
import { prettyKeys } from "./view";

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
  const parts = model ? [model.listens] : [];
  if (model?.speaks && voice.spoken_replies) parts.push(model.speaks);
  const missing = parts.filter((p) => !p.installed).reduce((sum, p) => sum + p.bytes, 0);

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
          {parts.map((part) => (
            <p key={part.name}>
              <strong>{part.name}</strong>{" "}
              {part === model.speaks ? "reads replies out" : "understands you"}.{" "}
              {megabytes(part.bytes)}, licence {part.license}.
              {part.installed && " It is on this computer."}
            </p>
          ))}
          {model.experimental && <p>It makes many mistakes, so check its words.</p>}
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
          ) : missing === 0 ? (
            <button type="button" onClick={() => run(api.removeSpeechModel())}>
              Remove from this computer
            </button>
          ) : (
            <button
              type="button"
              className="primary"
              onClick={() => run(api.downloadSpeechModel())}
            >
              Download {megabytes(missing)}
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
          model && !model.speaks
            ? "There is no voice for this language yet."
            : "The voice runs on this computer. Speaking interrupts it."
        }
        checked={voice.spoken_replies && model?.speaks !== null}
        disabled={model?.speaks === null}
        onChange={(spoken_replies) => change({ spoken_replies })}
      />
      <p className="hint">
        Saying “stop” stops a task, but it can be misheard. <kbd>Esc</kbd> twice always works. An
        approval can only be answered by clicking.
      </p>
    </>
  );
}
