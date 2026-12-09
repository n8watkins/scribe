"""Builds the speech / non-speech measurement set for Scribe's voice check.

Adapted from the reviewer's prep.py. Writes WAVs into OUT and a manifest
(lists.tsv: condition, path). Speech conditions are counted as misses when not
transcribed and pasted; NONSPEECH conditions as false accepts when pasted.
"""
import glob, os, random, subprocess, sys

ROOT = os.environ.get("VOICE_CHECK_DIR") or sys.exit("Set VOICE_CHECK_DIR (see README.md)")
D = f"{ROOT}/data"
O = f"{ROOT}/out"
os.makedirs(O, exist_ok=True)
random.seed(1)
lists = {}


def sox(*a):
    subprocess.run(["sox", *a], check=True, stderr=subprocess.DEVNULL)


def dur(p):
    return subprocess.check_output(["soxi", "-D", p]).decode().strip()


def add(cond, path):
    lists.setdefault(cond, []).append(path)


room = f"{O}/room16.wav"
sox("-n", "-r", "16000", "-c", "1", "-b", "16", room, "synth", "3", "brownnoise", "vol", "0.003")
silence = sorted(glob.glob(f"{D}/sc_test/_silence_/*.wav")) or sorted(glob.glob(f"{D}/sc_full/_background_noise_/*.wav"))
bg_long = sorted(glob.glob(f"{D}/sc_full/_background_noise_/*.wav"))

libri = []
base_dir = f"{D}/libri/LibriSpeech/dev-clean-2"
for spk in sorted(os.listdir(base_dir)):
    files = sorted(glob.glob(f"{base_dir}/{spk}/*/*.flac"))
    libri += [(spk, f) for f in files[:2]]
for i, (spk, f) in enumerate(libri):
    base = f"{O}/ls_{spk}_{i}"
    w = base + "_16k.wav"
    sox(f, "-b", "16", w)
    add("libri_16k", w)
    sox(w, "-r", "48000", base + "_48k.wav")
    add("libri_48k", base + "_48k.wav")
    sox(w, "-r", "44100", base + "_44k.wav")
    add("libri_44k", base + "_44k.wav")
    for g in [6, 18, 24]:
        sox(w, f"{base}_m{g}.wav", "norm", f"-{g}")
        add(f"libri_peak_-{g}dBFS", f"{base}_m{g}.wav")
    sox(w, base + "_rev.wav", "reverb", "80", "50", "100", "norm", "-12")
    sox("-m", base + "_rev.wav", room, base + "_far.wav", "trim", "0", dur(w))
    add("libri_far_mic", base + "_far.wav")
    n = random.choice(bg_long)
    sox(n, base + "_bg.wav", "remix", "1", "rate", "16000", "repeat", "30", "trim", "0", dur(w), "norm", "-11")
    sox(w, base + "_sp.wav", "norm", "-6")
    sox("-m", base + "_sp.wav", base + "_bg.wav", base + "_snr5.wav")
    add("libri_over_noise_5dB", base + "_snr5.wav")
    sox(base + "_bg.wav", base + "_bg0.wav", "norm", "-6")
    sox("-m", base + "_sp.wav", base + "_bg0.wav", base + "_snr0.wav")
    add("libri_over_noise_0dB", base + "_snr0.wav")
    sox("-n", "-r", "16000", "-c", "1", base + "_mus.wav", "synth", dur(w), "pluck", "C3", "pluck", "G3", "square", "55", "norm", "-12")
    sox("-m", base + "_sp.wav", base + "_mus.wav", base + "_overmus.wav")
    add("libri_over_music", base + "_overmus.wav")

for word in ["yes", "no", "up", "down", "left", "right", "on", "off", "stop", "go"]:
    files = sorted(glob.glob(f"{D}/sc_test/{word}/*.wav"))[:40]
    for j, f in enumerate(files):
        add("word_as_recorded", f)
        base = f"{O}/sc_{word}_{j}"
        sox(room, f, room, "-r", "48000", base + "_dict48.wav")
        add("word_in_dictation_48k", base + "_dict48.wav")
        sox(f, base + "_n6.wav", "norm", "-6")
        add("word_peak_-6dBFS", base + "_n6.wav")
        sox(f, base + "_m18.wav", "norm", "-18")
        add("word_peak_-18dBFS", base + "_m18.wav")
        sox(f, base + "_m24.wav", "norm", "-24")
        add("word_peak_-24dBFS", base + "_m24.wav")

# Non-speech.
for f in silence[:200]:
    add("NONSPEECH_background_noise_1s", f)
for k, f in enumerate(bg_long):
    p = f"{O}/bg_{k}.wav"
    sox(f, p, "remix", "1", "rate", "16000", "trim", "0", "3")
    add("NONSPEECH_background_noise_3s", p)
    q = f"{O}/bg_{k}_loud.wav"
    sox(p, q, "norm", "-6")
    add("NONSPEECH_background_noise_loud", q)

# Key clicks: a sharp broadband burst ringing down, as the dictation key at
# the start and at the stop of an empty dictation, in a quiet room.
for k in range(30):
    p = f"{O}/click_{k}.wav"
    click = f"{O}/clickburst_{k}.wav"
    sox("-n", "-r", "16000", "-b", "16", "-c", "1", click, "synth", "0.04", "whitenoise", "fade", "q", "0", "0.04", "0.035", "vol", str(0.3 + 0.02 * k))
    sox(room, click, room, click, room, "-r", "48000", p, "trim", "0", "6")
    add("NONSPEECH_key_clicks_in_room", p)

# Typing: 15 clicks in 2 s.
for k in range(10):
    parts = []
    for j in range(15):
        c = f"{O}/type_{k}_{j}.wav"
        sox("-n", "-r", "48000", "-c", "1", c, "synth", f"{0.03 + 0.005 * (j % 3)}", "whitenoise", "fade", "q", "0", "0.03", "0.025", "vol", "0.4", "pad", "0", f"{0.08 + 0.02 * ((j * 7 + k) % 5)}")
        parts.append(c)
    p = f"{O}/typing_{k}.wav"
    sox(*parts, p)
    add("NONSPEECH_typing", p)

# Breath: band-limited noise swells.
for k in range(10):
    p = f"{O}/breath_{k}.wav"
    sox("-n", "-r", "48000", "-c", "1", p, "synth", "1.2", "pinknoise", "sinc", "300-3000", "fade", "h", "0.4", "1.2", "0.6", "vol", str(0.05 + 0.02 * k))
    add("NONSPEECH_breath", p)

with open(f"{O}/lists.tsv", "w") as out:
    for cond, paths in lists.items():
        for p in paths:
            out.write(f"{cond}\t{p}\n")
print({k: len(v) for k, v in lists.items()})
