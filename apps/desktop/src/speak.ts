/** Reads a reply out, if this computer has a voice of its own for the language.
 * Some voices send the text to a server. Those are never used. */
export function speak(text: string, language: string) {
  if (!("speechSynthesis" in window)) return;
  const code = language === "auto" ? "en" : language;
  const voice = speechSynthesis
    .getVoices()
    .find((v) => v.localService && v.lang.toLowerCase().startsWith(code));
  if (!voice) return;
  const words = new SpeechSynthesisUtterance(text);
  words.voice = voice;
  words.lang = voice.lang;
  speechSynthesis.cancel();
  speechSynthesis.speak(words);
}

export function hush() {
  if ("speechSynthesis" in window) speechSynthesis.cancel();
}
