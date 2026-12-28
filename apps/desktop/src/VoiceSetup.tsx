import { useEffect, useState } from "react";
import { api, asProblem, megabytes } from "./api";
import type { SpeechModel, SpeechState } from "./types";

/** Comes after the first click on the microphone. Nothing is downloaded and no
 * microphone is opened before the user has clicked on a button that says so. */
export function VoiceSetup({ speech, close }: { speech: SpeechState; close: () => void }) {
  const [model, setModel] = useState<SpeechModel | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  useEffect(() => {
    api
      .speech()
      .then((s) => setModel(s.model))
      .catch(console.error);
  }, []);

  const run = (what: Promise<void>) => {
    setProblem(null);
    what.catch((e: unknown) => setProblem(asProblem(e).text));
  };
  const parts = model ? [model.listens, ...(model.speaks ? [model.speaks] : [])] : [];
  const missing = parts.filter((p) => !p.installed);
  const size = megabytes(missing.reduce((sum, p) => sum + p.bytes, 0));
  const { download, status } = speech;

  return (
    <section className="setup" aria-label="Set up voice">
      {status === "ready" && !download ? (
        <>
          <p>
            <strong>Voice is ready.</strong> Click the microphone and talk. It stays on until you
            click it again, and anyone in the room can then give commands.
          </p>
          <div className="buttons">
            <button
              type="button"
              className="primary"
              onClick={() => {
                run(api.toggleMicrophone());
                close();
              }}
            >
              Start talking
            </button>
            <button type="button" onClick={close}>
              Later
            </button>
          </div>
        </>
      ) : download ? (
        <>
          <p>
            Downloading voice: {megabytes(download.done)} of {megabytes(download.total)}
          </p>
          <progress aria-label="Download" value={download.done} max={download.total} />
          <div className="buttons">
            <button type="button" onClick={() => run(api.cancelSpeechDownload())}>
              Pause the download
            </button>
          </div>
        </>
      ) : status === "loading" ? (
        <p role="status">Voice is starting. This takes a few seconds.</p>
      ) : (
        <>
          <p>
            <strong>Talk to Updraft.</strong> Your voice is turned into text on this computer, for
            free. The sound is never sent or saved. Replies are read out, and you can interrupt them
            by speaking.
          </p>
          {missing.length > 0 && (
            <p className="note">
              {missing.map((p) => `${p.name} (licence ${p.license})`).join(" and ")}. This is
              downloaded once.
            </p>
          )}
          <div className="buttons">
            <button
              type="button"
              className="primary"
              disabled={!model}
              onClick={() => run(api.setUpVoice())}
            >
              {missing.length > 0 ? `Download ${size}` : "Turn on voice"}
            </button>
            <button type="button" onClick={close}>
              Not now
            </button>
          </div>
        </>
      )}
      {problem && <p role="alert">{problem}</p>}
    </section>
  );
}
