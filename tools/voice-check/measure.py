"""Runs Silero VAD (whisper.cpp's whisper-vad-speech-segments) and the old
loudness gate over every clip in out/lists.tsv; writes out/vad.tsv:
path, vad speech ms, vad segments, old gate (0/1).
"""
import array, math, os, re, subprocess, sys, wave
from concurrent.futures import ThreadPoolExecutor

ROOT = os.environ.get("VOICE_CHECK_DIR") or sys.exit("Set VOICE_CHECK_DIR (see README.md)")
O = f"{ROOT}/out"
VAD = f"{ROOT}/whisper.cpp/build/bin/whisper-vad-speech-segments"
MODEL = sys.argv[1] if len(sys.argv) > 1 else f"{ROOT}/ggml-silero-v5.1.2.bin"
# Scribe's own setting (crates/scribe-core/src/voice.rs, MIN_SPEECH_MS). The
# tool's short options are not all parsed; use the long ones.
EXTRA = sys.argv[2:] or ["--vad-min-speech-duration-ms", "60"]
SEG = re.compile(r"start = ([0-9.]+), end = ([0-9.]+)")


def old_gate(path):
    tmp = path + ".g16.wav"
    subprocess.run(["sox", path, "-r", "16000", "-c", "1", "-b", "16", tmp], check=True, stderr=subprocess.DEVNULL)
    with wave.open(tmp) as w:
        data = array.array("h", w.readframes(w.getnframes()))
    os.remove(tmp)
    win = 480
    for i in range(0, len(data) - win + 1, win):
        s = sum((x / 32767.0) ** 2 for x in data[i:i + win]) / win
        if math.sqrt(s) >= 0.03:
            return 1
    return 0


def vad(path):
    # Scribe runs it on the 16 kHz WAV it writes for the speech model; the
    # tool reads samples at 16 kHz without resampling.
    tmp = path + ".v16.wav"
    subprocess.run(["sox", path, "-r", "16000", "-c", "1", "-b", "16", tmp], check=True, stderr=subprocess.DEVNULL)
    out = subprocess.run([VAD, "-vm", MODEL, "-f", tmp, "-np", "-t", "1", *EXTRA], capture_output=True, text=True).stdout
    os.remove(tmp)
    segs = [(float(a), float(b)) for a, b in SEG.findall(out)]
    # whisper.cpp prints centiseconds.
    return int(sum(b - a for a, b in segs) * 10), len(segs)


def one(line):
    cond, path = line.rstrip("\n").split("\t")
    ms, n = vad(path)
    return f"{path}\t{ms}\t{n}\t{old_gate(path)}\n"


lines = open(f"{O}/lists.tsv").readlines()
with ThreadPoolExecutor(8) as pool:
    results = list(pool.map(one, lines))
name = os.environ.get("OUTNAME", "vad.tsv")
open(f"{O}/{name}", "w").writelines(results)
print(len(results))
