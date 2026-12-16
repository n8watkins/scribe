# Learned-words eval

A small, contrived test of how well a cloud model judges "learned words" fixes: given the words a user's projects use (product names, CLI tools, packages, code identifiers, people), can it find where a dictation transcript got one of them wrong, and give the right spelling, without touching anything else?

It exists to compare Gemini Flash models with Claude Haiku and Sonnet for the remote mode of the learned-words feature.

## What it measures

- **Precision**: of the fixes a model proposes, how many are right.
- **Recall**: of the planted errors, how many it fixes.
- **F1** of the two.
- **Traps changed**: how often it edits text that must stay as it is (ordinary English uses of product names, already-correct terms, sound-alike words, out-of-scope typos and numbers).
- **Clean transcripts touched**: how many error-free transcripts got any edit at all.
- **Invalid JSON rate**, **average latency** and **token use**.
- **Recall by kind** of error.

## Limits

- Everything is fictional and written by hand: 8 made-up projects and 80 made-up transcripts.
  The errors are the kinds speech-to-text engines make, but they were planted, not recorded, so real misrecognitions will be messier.
- The ground truth reflects one reading of each sentence.
  A few identifiers (for example "next opening" for `nextOpening`) depend on context, and a reasonable model may disagree.
- 80 transcripts is small: a difference of a few points between models is noise.
- The whole glossary goes into every prompt (about 70 terms).
  A real user's glossary can be far larger, and Scribe would send only candidate terms, so this does not test retrieval.
- Latency depends on the network and the provider's load at the time of the run, and Claude latencies measured through a different client are not directly comparable to Gemini's.

## Files

- `fixtures/projects.json`: the glossary, 8 projects with 9 to 10 terms each.
- `fixtures/transcripts.jsonl`: one transcript per line, `{ id, project, text, fixes, traps }`.
  `project` is a project id or `null` (dictated outside any project).
  Each fix is `{ span, replacement, kind }`, where `span` is the exact wrong text as written and `replacement` the glossary spelling.
  Each trap is `{ span, why }`: text that must not change.
  Kinds: `phonetic` (spelled by sound), `split_join` (split or joined words), `digits_as_words`, `case_hyphen` (wrong case, hyphen or underscore of an identifier), `person_name`, and `cross_project` (a term from a project other than the tagged one, whatever its surface error).
- `prompt.md`: the one fixed instruction and output schema, with `{{GLOSSARY}}`, `{{PROJECT}}` and `{{TRANSCRIPT}}` placeholders.
- `check-fixtures.mjs`: validates the fixtures and prints the dataset's makeup.
- `render-prompts.mjs`: writes one full prompt per transcript to `out/prompts/<id>.txt` and their order to `out/prompts/index.jsonl`.
- `run-gemini.mjs`: runs the prompts through a Gemini model.
- `score.mjs`: scores every `out/results/*.jsonl`.
- `lib.mjs`, `score.test.mjs`: shared code and the scorer's tests.

`out/` is git-ignored.

## Prompt design

One prompt per transcript, not batches.
Each prompt holds the same instruction, the full glossary, the transcript's project tag and the transcript, and asks for JSON only:

```json
{"fixes":[{"span":"quill mate","replacement":"Quillmate","confidence":0.95,"reason":"product name split"}]}
```

One prompt per transcript keeps each judgement independent (a bad answer cannot spill into its neighbors), gives a latency per call that matches how Scribe would call the model after a dictation, and makes an invalid reply cost one transcript only.
Every model gets the exact same rendered files.

## Scoring rule

A predicted fix (span P, replacement R) is correct when some occurrence of P in the transcript overlaps one or more ground-truth fixes, and applying the prediction alone gives exactly the same text as applying those ground-truth fixes.
So `quill mate -> Quillmate` and `in quill mate -> in Quillmate` both count, while `quill mate -> QuillMate` does not: the replacement is case-sensitive.
One prediction that correctly covers two adjacent fixes counts for both.
Each ground-truth fix can be matched once; a repeated prediction is a false positive.
A prediction whose span is not in the transcript is a false positive, and one whose span equals its replacement is ignored.
A wrong prediction that overlaps a trap also counts as a trap change.
A reply is invalid when it is not a JSON object with a `fixes` array after stripping at most one Markdown code fence; an invalid or missing reply scores as no fixes.

## Running

From the repository root:

```sh
node tools/learned-words-eval/check-fixtures.mjs
node --test tools/learned-words-eval/
node tools/learned-words-eval/render-prompts.mjs
```

### Gemini

The key comes from `GEMINI_API_KEY` only (this folder's `.env.pass` names it `scribe/GEMINI_API_KEY`); it is sent in a header and never printed.
Run from this folder so `pass-env` finds `.env.pass`:

```sh
cd tools/learned-words-eval
pass-env run -- node run-gemini.mjs --list-models
pass-env run -- node run-gemini.mjs --model gemini-3.5-flash
node run-gemini.mjs --dry-run      # renders prompts, makes no network call
```

`--only t001,t002` limits a run to some transcripts.
Requests use `temperature: 0` and JSON response mode (`responseMimeType: application/json`), with the model's default thinking settings, and retry on 429 and 5xx.

### Claude

Claude models are run by the agent session, not by a script here.
For each line of `out/prompts/index.jsonl`, in order, send the content of `out/prompts/<file>` as the single user message (no system prompt, temperature 0 where the client allows it) and record the reply.
Write one file per model to `out/results/<model>.jsonl`, for example `out/results/claude-haiku-5-5.jsonl` and `out/results/claude-sonnet-5-5.jsonl`, one JSON object per line:

```json
{"id":"t001","model":"claude-haiku-5-5","raw":"{\"fixes\":[...]}","error":null,"latency_ms":812,"usage":{"input_tokens":1450,"output_tokens":60,"thinking_tokens":0}}
```

- `id` (required): the transcript id.
- `model` (required): the model name.
- `raw` (required): the model's reply text exactly as returned, not parsed or cleaned up; `null` if the request failed.
- `error`: `null`, or a short error message when the request failed.
- `latency_ms`: wall time of the request in milliseconds, or `null` if not measured.
- `usage`: `{ input_tokens, output_tokens, thinking_tokens }`, or `null` if not known.

The scorer reads `raw` and does the parsing itself, so every model is judged by the same rule.
A missing id counts as an invalid reply.

### Scores

```sh
node tools/learned-words-eval/score.mjs            # one summary per model
node tools/learned-words-eval/score.mjs --details  # plus every wrong and missed fix
```
