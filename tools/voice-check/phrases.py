"""What the model wrote for non-speech clips, and the final outcome per
condition with the decision in crates/scribe-core/src/voice.rs (Verdict and
holds_back): both signals find speech, typed; neither, not typed (kept for
Transcribe anyway); they disagree, typed unless the text is only the model's
silence words.

usage: phrases.py <vad tsv> <model>
"""
import collections, os, re, sys

ROOT = os.environ.get("VOICE_CHECK_DIR") or sys.exit("Set VOICE_CHECK_DIR (see README.md)")
O = f"{ROOT}/out"
vad_name, model = sys.argv[1], sys.argv[2]

# Keep in step with SILENCE_PHRASES and NOISE_PHRASES in
# crates/scribe-core/src/voice.rs.

STRONG = {
    "you", "thank you", "thank you so much", "thank you very much",
    "thanks for watching", "thank you for watching",
    "thank you for watching and ill see you next time", "please subscribe",
    "subtitles by the amaraorg community",
}
WEAK = {"oh", "uh", "um", "ugh", "hmm", "okay", "so", "bye", "bye bye", "the end", "thanks"}


def is_silence(text, weak=True):
    norm = "".join(c.lower() if c.isalnum() or c.isspace() or c in ".!?" else " " for c in text)
    parts = [" ".join(s.split()) for s in re.split(r"[.!?]", norm)]
    allowed = STRONG | WEAK if weak else STRONG
    return all(p in allowed for p in parts if p)


res = {}
for line in open(f"{O}/{vad_name}"):
    p, ms, n, gate = line.rstrip("\n").split("\t")
    res[p] = (int(ms) > 0, gate == "1")
text = {}
for line in open(f"{O}/text_{model}.tsv"):
    p, t = (line.rstrip("\n").split("\t") + [""])[:2]
    text[p] = t

groups = collections.OrderedDict()
for line in open(f"{O}/lists.tsv"):
    c, p = line.rstrip("\n").split("\t")
    groups.setdefault(c, []).append(p)

nonspeech_text = collections.Counter()
for c, paths in groups.items():
    if c.startswith("NONSPEECH"):
        for p in paths:
            if p in text:
                nonspeech_text[text[p].strip()] += 1
print("Model output on non-speech clips:")
for t, n in nonspeech_text.most_common(40):
    print(f"  {n:4d}  {t!r}  silence={is_silence(t)}")

print(f"\n{'condition':34s} {'n':>4s} {'typed%':>7s}  (miss% for speech = 100 - typed%)")
missed_examples = []
for c, paths in groups.items():
    typed = 0
    for p in paths:
        vad, gate = res[p]
        if vad and gate:
            ok = True
        elif not vad and not gate:
            ok = False
        else:
            # The detector found speech the gate didn't (quiet speech): only
            # the classic silence phrases are held back. The gate passed but
            # the detector found no voice (a click, noise): hesitation
            # sounds are held back too.
            ok = not is_silence(text.get(p, ""), weak=not vad)
        typed += ok
        if not ok and not c.startswith("NONSPEECH") and len(missed_examples) < 30:
            missed_examples.append((c, os.path.basename(p), vad, gate, text.get(p)))
    n = len(paths)
    rate = typed / n if c.startswith("NONSPEECH") else 1 - typed / n
    label = "false accept" if c.startswith("NONSPEECH") else "miss"
    print(f"{c:34s} {n:4d} {rate*100:6.1f}%  {label}")
print("\nSome misses:")
for m in missed_examples:
    print("  ", m)
