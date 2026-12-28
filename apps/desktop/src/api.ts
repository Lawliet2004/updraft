import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState } from "react";
import type {
  AgentEvent,
  Decision,
  HistoryEntry,
  Mark,
  Overview,
  Problem,
  Settings,
  SpeechModel,
  SpeechState,
} from "./types";

export const api = {
  overview: () => invoke<Overview>("overview"),
  submit: (text: string) => invoke<void>("submit", { text }),
  speech: () => invoke<{ state: SpeechState; model: SpeechModel | null }>("speech"),
  setUpVoice: () => invoke<void>("set_up_voice"),
  toggleMicrophone: () => invoke<void>("toggle_microphone"),
  microphones: () => invoke<string[]>("microphones"),
  downloadSpeechModel: () => invoke<void>("download_speech_model"),
  cancelSpeechDownload: () => invoke<void>("cancel_speech_download"),
  removeSpeechModel: () => invoke<void>("remove_speech_model"),
  stop: () => invoke<void>("stop"),
  resume: () => invoke<void>("resume"),
  decide: (id: string, decision: Decision) => invoke<void>("decide", { id, decision }),
  dismiss: () => invoke<void>("dismiss"),
  focusBar: () => invoke<void>("focus_bar"),
  resizeBar: (height: number) => invoke<void>("resize_bar", { height }),
  dragBar: (x: number, y: number) => invoke<boolean>("drag_bar", { x, y }),
  keepBarPosition: () => invoke<void>("keep_bar_position"),
  openSettings: () => invoke<void>("open_settings"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  signIn: (newAccount: boolean) => invoke<boolean>("sign_in", { newAccount }),
  cancelSignIn: () => invoke<void>("cancel_sign_in"),
  signOut: () => invoke<"revoked" | "not_confirmed" | "was_not_signed_in">("sign_out"),
  saveKey: (key: string) => invoke<void>("save_key", { key }),
  deleteKey: () => invoke<void>("delete_key"),
  refreshModels: () => invoke<void>("refresh_models"),
  history: () => invoke<HistoryEntry[]>("history"),
  clearHistory: () => invoke<void>("clear_history"),
  overlayPlace: () => invoke<{ x: number; y: number; scale: number }>("overlay_place"),
  removeMark: (id: string) => invoke<void>("remove_mark", { id }),
  openLink: (link: "manage_usage" | "api_keys" | "source") => invoke<void>("open_link", { link }),
  quit: () => invoke<void>("quit"),
};

export function asProblem(e: unknown): Problem {
  if (typeof e === "object" && e !== null && "code" in e && "text" in e) return e as Problem;
  return { code: "other", text: String(e) };
}

export const megabytes = (bytes: number) => `${Math.round(bytes / 1_000_000)} MB`;

/** Listens for as long as the component is shown. `run` must not change. */
export function useListener<T>(
  event: "events" | "marks" | "changed" | "focus-input" | "speech" | "refused" | "asking",
  run: (payload: T) => void,
) {
  useEffect(() => {
    const stop = listen<T>(event, (e) => run(e.payload));
    return () => {
      stop.then((unlisten) => unlisten()).catch(console.error);
    };
  }, [event, run]);
}

export const onEvents = (run: (events: AgentEvent[]) => void) => useListener("events", run);
export const onMarks = (run: (marks: Mark[]) => void) => useListener("marks", run);

/** The overview, kept up to date. `null` until the first answer. */
export function useOverview(): Overview | null {
  const [overview, setOverview] = useState<Overview | null>(null);
  const load = useCallback(() => {
    api.overview().then(setOverview).catch(console.error);
  }, []);
  useEffect(load, [load]);
  useListener("changed", load);
  return overview;
}

/** The microphone and the speech model. `null` until the first answer. */
export function useSpeech(): SpeechState | null {
  const [state, setState] = useState<SpeechState | null>(null);
  useEffect(() => {
    api
      .speech()
      // An event that came first is newer than this answer.
      .then((s) => setState((now) => now ?? s.state))
      .catch(console.error);
  }, []);
  useListener("speech", setState as (state: SpeechState) => void);
  return state;
}
