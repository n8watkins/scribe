"""Transcribes the clips the decision sends to the model when unsure, with
whisper-cli as Scribe calls it, for each model. Writes out/text_<model>.tsv:
path, text (one line).

usage: transcribe.py <vad tsv> <model> [all-nonspeech]
"""
import os, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

ROOT = os.environ.get("VOICE_CHECK_DIR") or sys.exit("Set VOICE_CHECK_DIR (see README.md)")
O = f"{ROOT}/out"
CLI = f"{ROOT}/whisper.cpp/build/bin/whisper-cli"
vad_name, model = sys.argv[1], sys.argv[2]
everything_nonspeech = len(sys.argv) > 3

res = {}
for line in open(f"{O}/{vad_name}"):
    p, ms, n, gate = line.rstrip("\n").split("\t")
    res[p] = (int(ms) > 0, gate == "1")
todo = []
for line in open(f"{O}/lists.tsv"):
    c, p = line.rstrip("\n").split("\t")
    vad, gate = res[p]
    if vad != gate or (everything_nonspeech and c.startswith("NONSPEECH")):
        todo.append(p)
todo = sorted(set(todo))


def one(p):
    tmp = p + ".t16.wav"
    subprocess.run(["sox", p, "-r", "16000", "-c", "1", "-b", "16", tmp], check=True, stderr=subprocess.DEVNULL)
    out = subprocess.run(
        [CLI, "-m", f"{ROOT}/ggml-{model}.bin", "-f", tmp, "-l", "en", "--no-timestamps", "--suppress-nst", "-t", "3", "-np"],
        capture_output=True, text=True,
    ).stdout
    os.remove(tmp)
    return f"{p}\t{' '.join(out.split())}\n"


with ThreadPoolExecutor(3) as pool:
    rows = list(pool.map(one, todo))
open(f"{O}/text_{model}.tsv", "w").writelines(rows)
print(len(rows))
