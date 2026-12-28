"""Makes recordings of spoken commands for the voice measurements.

    python3 -m venv target/piper && target/piper/bin/pip install piper-tts
    target/piper/bin/python tools/voice-samples.py <voices folder> <out folder>

The voices are synthetic and clearer than real speech, so results are a best
case. Nothing here is part of the app.
"""

import sys
import wave
from pathlib import Path

import numpy as np
from piper_tts import PiperVoice, SynthesisConfig

RATE = 16_000
ENGLISH = """Open Notepad|Scroll down a bit|Click the save button|Reply to Asha that Friday works
Switch to the browser|Open the downloads folder|Close this tab|Search for train tickets to Kolkata
Select all and copy it|Turn on dark mode|Make the title bold|Go back to the inbox
Rename this file to final report|Take me to the display settings|Zoom in twice|Start a new document
Move this window to the left|What does this error mean|Fill in my name and address|Undo that
Sort the table by price|Play the next song|Turn the volume down|Show me the hidden files
Add milk to the shopping list|Stop|Press control shift escape|Find the word budget in this page
Open the second result|Attach the latest photo"""
HINDI = """नोटपैड खोलो|नीचे स्क्रॉल करो|सेव बटन पर क्लिक करो|ब्राउज़र पर जाओ|डाउनलोड फ़ोल्डर खोलो
यह टैब बंद करो|कोलकाता की ट्रेन खोजो|सब कुछ चुनो और कॉपी करो|इस फ़ाइल का नाम बदलो|वापस जाओ
नया दस्तावेज़ बनाओ|आवाज़ कम करो|अगला गाना चलाओ|यह संदेश आशा को भेजो|रुको|खिड़की छोटी करो
पहला लिंक खोलो|कैलेंडर दिखाओ|कल की मीटिंग हटाओ|मौसम कैसा है|फ़ोटो को बड़ा करो|नया टैब खोलो
पिछले पन्ने पर जाओ|इसे सेव करो|सूची में दूध जोड़ो|स्क्रीन की रोशनी बढ़ाओ|यह शब्द मिटाओ
सबसे ऊपर जाओ|संगीत बंद करो|आशा को जवाब दो"""
MIXED = """Chrome खोलो और Gmail पर जाओ|Settings में dark mode चालू करो|यह file download करो
Asha को reply करो कि Friday ठीक है|Bluetooth बंद करो|इस tab को close करो
नया folder बनाओ और उसका नाम Photos रखो|Volume थोड़ा कम करो|Excel में नई sheet जोड़ो|Screenshot ले लो"""
SPEEDS = [1.1, 1.0, 0.87, 0.77]


class Voice:
    def __init__(self, folder: Path, name: str, model: str, speakers=(None,)):
        path = folder / f"{name}.tar.bz2" / name / f"{model}.onnx"
        self.voice = PiperVoice.load(path)
        self.rate = self.voice.config.sample_rate
        self.speakers = speakers

    def say(self, text: str, i: int) -> np.ndarray:
        config = SynthesisConfig(
            speaker_id=self.speakers[i % len(self.speakers)], length_scale=SPEEDS[i % 4]
        )
        parts = [c.audio_float_array for c in self.voice.synthesize(text, config)]
        sound = np.concatenate(parts)
        if self.rate == RATE:
            return sound
        # Good enough: cut the high tones, then pick new points in between.
        spectrum = np.fft.rfft(sound)
        spectrum[int(len(spectrum) * RATE / self.rate) :] = 0
        smooth = np.fft.irfft(spectrum, len(sound))
        at = np.arange(int(len(sound) * RATE / self.rate)) * self.rate / RATE
        return np.interp(at, np.arange(len(sound)), smooth)


def pause(ms: int) -> np.ndarray:
    return np.zeros(RATE * ms // 1000)


def noise(sound: np.ndarray, level: float, seed: int) -> np.ndarray:
    hiss = np.random.default_rng(seed).normal(size=len(sound) + 8)
    return sound + np.convolve(hiss, np.ones(9) / 3, "valid") * level


def save(path: Path, sound: np.ndarray) -> None:
    with wave.open(str(path), "wb") as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(RATE)
        wav.writeframes((np.clip(sound, -1, 1) * 32767).astype("<i2").tobytes())


def main() -> None:
    voices, out = Path(sys.argv[1]), Path(sys.argv[2]).resolve()
    english = [
        Voice(voices, "vits-piper-en_US-amy-low-int8", "en_US-amy-low"),
        Voice(voices, "vits-piper-en_GB-vctk-medium-int8", "en_GB-vctk-medium", (3, 11, 27, 42, 68, 90)),
    ]
    hindi = [
        Voice(voices, "vits-piper-hi_IN-pratham-medium-int8", "hi_IN-pratham-medium"),
        Voice(voices, "vits-piper-hi_IN-priyamvada-medium-int8", "hi_IN-priyamvada-medium"),
    ]
    for name, phrases, speakers in [("en", ENGLISH, english), ("hi", HINDI, hindi), ("mixed", MIXED, hindi)]:
        folder = out / name
        folder.mkdir(parents=True, exist_ok=True)
        lines = []
        for i, phrase in enumerate(phrases.replace("\n", "|").split("|")):
            sound = np.concatenate([pause(500), speakers[i % 2].say(phrase, i), pause(200)])
            save(folder / f"{i:02}.wav", noise(sound, 0.002, i))
            lines.append(f"{folder}/{i:02}.wav\t{phrase}\n")
        (out / f"{name}.tsv").write_text("".join(lines))

    # A correction with 30 mixes of voice, speed, pauses and background noise.
    folder = out / "corrections"
    folder.mkdir(exist_ok=True)
    lines = []
    for i in range(30):
        voice = english[i % 2]
        sound = np.concatenate([
            pause(400), voice.say("Click A.", i), pause([0, 100, 200, 300, 400, 500][i % 6]),
            voice.say("No wait,", i), pause([0, 150, 300][i % 3]), voice.say("click B.", i), pause(200),
        ])
        save(folder / f"{i:02}.wav", noise(sound, [0, 0.002, 0.006][i // 2 % 3], i))
        lines.append(f"{folder}/{i:02}.wav\tClick A. No wait, click B.\n")
    (out / "corrections.tsv").write_text("".join(lines))


main()
