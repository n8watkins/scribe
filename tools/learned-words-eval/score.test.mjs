// node --test tools/learned-words-eval/
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { parseModelOutput, scoreRun, scoreTranscript } from './lib.mjs';

const t = {
  id: 't900',
  project: 'quillmate',
  text: 'In quill mate rerun the pass vault tests, not the orbit of the moon.',
  fixes: [
    { span: 'quill mate', replacement: 'Quillmate', kind: 'split_join' },
    { span: 'pass vault', replacement: 'pass-vault', kind: 'cross_project' },
  ],
  traps: [{ span: 'the orbit of the moon', why: 'ordinary English' }],
};
const clean = { id: 't901', project: null, text: 'Open the settings page.', fixes: [], traps: [] };

const fix = (span, replacement) => ({ span, replacement, confidence: 0.9, reason: '' });

test('exact span match counts as correct', () => {
  const s = scoreTranscript(t, [fix('quill mate', 'Quillmate'), fix('pass vault', 'pass-vault')]);
  assert.equal(s.tp, 2);
  assert.equal(s.fp, 0);
  assert.equal(s.fn, 0);
});

test('wider span with the same resulting text counts as correct', () => {
  const s = scoreTranscript(t, [fix('In quill mate', 'In Quillmate')]);
  assert.equal(s.tp, 1);
  assert.equal(s.fp, 0);
  assert.equal(s.fn, 1);
});

test('replacement is case-sensitive', () => {
  const s = scoreTranscript(t, [fix('quill mate', 'QuillMate')]);
  assert.equal(s.tp, 0);
  assert.equal(s.fp, 1);
});

test('one prediction covering two gold fixes counts for both', () => {
  const t2 = { ...t, text: 'Run quill mate pass vault now.', traps: [] };
  const s = scoreTranscript(t2, [fix('quill mate pass vault', 'Quillmate pass-vault')]);
  assert.equal(s.tp, 2);
  assert.equal(s.correctPredictions, 1);
  assert.equal(s.fp, 0);
});

test('a duplicate prediction on the same gold fix is a false positive', () => {
  const s = scoreTranscript(t, [fix('quill mate', 'Quillmate'), fix('quill mate', 'Quillmate')]);
  assert.equal(s.tp, 1);
  assert.equal(s.fp, 1);
});

test('changing a trap is a trap hit and a false positive', () => {
  const s = scoreTranscript(t, [fix('orbit', 'Orbit')]);
  assert.equal(s.trapHits, 1);
  assert.equal(s.fp, 1);
});

test('a span not in the transcript is a false positive', () => {
  const s = scoreTranscript(t, [fix('quillmate', 'Quillmate')]);
  assert.equal(s.spanNotFound, 1);
  assert.equal(s.fp, 1);
});

test('a no-op fix is ignored', () => {
  const s = scoreTranscript(t, [fix('pass vault', 'pass vault')]);
  assert.equal(s.fp, 0);
  assert.equal(s.predictionCount, 0);
});

test('parser accepts bare JSON and one code fence, rejects prose', () => {
  assert.equal(parseModelOutput('{"fixes":[]}').ok, true);
  assert.equal(parseModelOutput('```json\n{"fixes":[]}\n```').ok, true);
  assert.equal(parseModelOutput('Sure! {"fixes":[]}').ok, false);
  assert.equal(parseModelOutput('{"fix":[]}').ok, false);
  assert.equal(parseModelOutput(null).ok, false);
});

test('scoreRun aggregates precision, recall, invalid rate, latency and tokens', () => {
  const results = [
    {
      id: 't900',
      raw: JSON.stringify({ fixes: [fix('quill mate', 'Quillmate'), fix('orbit', 'Orbit')] }),
      latency_ms: 100,
      usage: { input_tokens: 10, output_tokens: 5 },
    },
    { id: 't901', raw: 'not json', latency_ms: 300, usage: { input_tokens: 8, output_tokens: 2 } },
  ];
  const s = scoreRun([t, clean], results);
  assert.equal(s.precision, 0.5);
  assert.equal(s.recall, 0.5);
  assert.equal(s.f1, 0.5);
  assert.equal(s.invalid, 1);
  assert.equal(s.invalidRate, 0.5);
  assert.equal(s.trapHits, 1);
  assert.equal(s.avgLatencyMs, 200);
  assert.equal(s.inputTokens, 18);
  assert.equal(s.outputTokens, 7);
  assert.equal(s.byKind.split_join.found, 1);
  assert.equal(s.byKind.cross_project.found, 0);
});

test('a missing result counts as invalid and misses every fix', () => {
  const s = scoreRun([t], []);
  assert.equal(s.invalid, 1);
  assert.equal(s.fn, 2);
  assert.equal(s.answered, 0);
});
