// Shared helpers for the learned-words eval: loading fixtures, rendering prompts,
// parsing model output and scoring. No dependencies beyond Node itself.
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

export const EVAL_DIR = dirname(fileURLToPath(import.meta.url));
export const FIXTURES_DIR = join(EVAL_DIR, 'fixtures');
export const OUT_DIR = join(EVAL_DIR, 'out');
export const PROMPTS_DIR = join(OUT_DIR, 'prompts');
export const RESULTS_DIR = join(OUT_DIR, 'results');

export const KINDS = [
  'phonetic',
  'split_join',
  'digits_as_words',
  'case_hyphen',
  'person_name',
  'cross_project',
];

export function readJsonl(path) {
  return readFileSync(path, 'utf8')
    .split('\n')
    .filter((line) => line.trim() !== '')
    .map((line, i) => {
      try {
        return JSON.parse(line);
      } catch (err) {
        throw new Error(`${path}:${i + 1}: ${err.message}`);
      }
    });
}

export function loadProjects(dir = FIXTURES_DIR) {
  return JSON.parse(readFileSync(join(dir, 'projects.json'), 'utf8')).projects;
}

export function loadTranscripts(dir = FIXTURES_DIR) {
  return readJsonl(join(dir, 'transcripts.jsonl'));
}

export function loadTemplate() {
  return readFileSync(join(EVAL_DIR, 'prompt.md'), 'utf8');
}

/** Every start index of `needle` in `hay` (case-sensitive, may overlap). */
export function occurrences(hay, needle) {
  const out = [];
  if (!needle) return out;
  let i = hay.indexOf(needle);
  while (i !== -1) {
    out.push(i);
    i = hay.indexOf(needle, i + 1);
  }
  return out;
}

export function renderGlossary(projects) {
  const lines = [];
  for (const p of projects) {
    lines.push(`Project "${p.id}" (${p.description})`);
    const byType = new Map();
    for (const t of p.terms) {
      if (!byType.has(t.type)) byType.set(t.type, []);
      byType.get(t.type).push(t.notes ? `${t.term} (${t.notes})` : t.term);
    }
    for (const [type, terms] of byType) {
      lines.push(`  ${type}: ${terms.join(', ')}`);
    }
  }
  return lines.join('\n');
}

export function renderPrompt(template, projects, transcript) {
  const project = transcript.project ?? 'none (dictated outside any project)';
  return template
    .replace('{{GLOSSARY}}', renderGlossary(projects))
    .replace('{{PROJECT}}', project)
    .replace('{{TRANSCRIPT}}', transcript.text);
}

/**
 * Parse a model's raw reply. Accepts bare JSON, or JSON wrapped in one
 * Markdown code fence (models add these often; we do not penalize it).
 * Returns { ok, fixes, error }.
 */
export function parseModelOutput(raw) {
  if (typeof raw !== 'string') return { ok: false, fixes: [], error: 'no output' };
  let text = raw.trim();
  const fence = text.match(/^```[a-zA-Z]*\s*\n([\s\S]*?)\n?```$/);
  if (fence) text = fence[1].trim();
  let data;
  try {
    data = JSON.parse(text);
  } catch (err) {
    return { ok: false, fixes: [], error: `invalid JSON: ${err.message}` };
  }
  if (!data || typeof data !== 'object' || !Array.isArray(data.fixes)) {
    return { ok: false, fixes: [], error: 'missing "fixes" array' };
  }
  const fixes = [];
  for (const f of data.fixes) {
    if (!f || typeof f.span !== 'string' || typeof f.replacement !== 'string') {
      return { ok: false, fixes: [], error: 'fix without string span/replacement' };
    }
    fixes.push({
      span: f.span,
      replacement: f.replacement,
      confidence: typeof f.confidence === 'number' ? f.confidence : null,
      reason: typeof f.reason === 'string' ? f.reason : '',
    });
  }
  return { ok: true, fixes, error: null };
}

function applyEdits(text, edits) {
  // edits: [{start, end, replacement}], non-overlapping
  const sorted = [...edits].sort((a, b) => b.start - a.start);
  let out = text;
  for (const e of sorted) out = out.slice(0, e.start) + e.replacement + out.slice(e.end);
  return out;
}

const overlaps = (a, b) => a.start < b.end && b.start < a.end;

/** Gold fixes and traps of one transcript as character ranges. */
export function goldRanges(t) {
  const fixes = t.fixes.map((f) => {
    const start = t.text.indexOf(f.span);
    return { ...f, start, end: start + f.span.length };
  });
  const traps = t.traps.map((tr) => {
    const start = t.text.indexOf(tr.span);
    return { ...tr, start, end: start + tr.span.length };
  });
  return { fixes, traps };
}

/**
 * Score one transcript's predictions against its ground truth.
 *
 * Matching rule: a predicted fix (span P, replacement R) is correct when some
 * occurrence of P in the transcript overlaps one or more gold fix ranges, and
 * applying the prediction alone to the transcript gives exactly the same text
 * as applying those overlapped gold fixes. So "quill mate" -> "Quillmate" and
 * "in quill mate" -> "in Quillmate" both match the gold fix, while
 * "quill mate" -> "QuillMate" (wrong case) does not. One prediction that
 * covers two adjacent gold fixes correctly counts for both. Each gold fix can
 * be matched once; extra predictions on it are false positives.
 */
export function scoreTranscript(t, predictions) {
  const { fixes: gold, traps } = goldRanges(t);
  const matchedGold = new Set();
  let tp = 0;
  let fp = 0;
  let trapHits = 0;
  let spanNotFound = 0;
  const details = [];

  for (const p of predictions) {
    const starts = occurrences(t.text, p.span);
    if (starts.length === 0) {
      spanNotFound++;
      fp++;
      details.push({ ...p, verdict: 'span_not_found' });
      continue;
    }
    if (p.span === p.replacement) {
      // A no-op "fix" changes nothing: ignore it rather than count it.
      details.push({ ...p, verdict: 'noop' });
      continue;
    }
    let matched = null;
    let hitTrap = false;
    for (const start of starts) {
      const range = { start, end: start + p.span.length };
      if (traps.some((tr) => overlaps(tr, range))) hitTrap = true;
      const overlapped = gold
        .map((g, i) => ({ g, i }))
        .filter(({ g }) => overlaps(g, range));
      if (overlapped.length === 0) continue;
      if (overlapped.some(({ i }) => matchedGold.has(i))) continue;
      const predicted = applyEdits(t.text, [{ ...range, replacement: p.replacement }]);
      const expected = applyEdits(
        t.text,
        overlapped.map(({ g }) => ({ start: g.start, end: g.end, replacement: g.replacement })),
      );
      if (predicted === expected) {
        matched = overlapped.map(({ i }) => i);
        break;
      }
    }
    if (matched) {
      for (const i of matched) matchedGold.add(i);
      tp += matched.length;
      details.push({ ...p, verdict: 'correct', gold: matched.map((i) => gold[i].span) });
    } else {
      fp++;
      if (hitTrap) trapHits++;
      details.push({ ...p, verdict: hitTrap ? 'trap' : 'wrong' });
    }
  }
  const missed = gold.filter((_, i) => !matchedGold.has(i));
  return {
    tp,
    fp,
    fn: missed.length,
    trapHits,
    spanNotFound,
    goldCount: gold.length,
    trapCount: traps.length,
    correctPredictions: details.filter((d) => d.verdict === 'correct').length,
    predictionCount: details.filter((d) => d.verdict !== 'noop').length,
    missed: missed.map((g) => ({ span: g.span, replacement: g.replacement, kind: g.kind })),
    matchedKinds: [...matchedGold].map((i) => gold[i].kind),
    details,
  };
}

/**
 * Score a whole model run. `results` is a list of result records
 * ({ id, raw, latency_ms, usage }); `transcripts` is the ground truth.
 * Missing ids count as invalid output.
 */
export function scoreRun(transcripts, results) {
  const byId = new Map(results.map((r) => [r.id, r]));
  const agg = {
    transcripts: transcripts.length,
    answered: 0,
    invalid: 0,
    tp: 0,
    fp: 0,
    fn: 0,
    correctPredictions: 0,
    predictionCount: 0,
    trapHits: 0,
    trapCount: 0,
    spanNotFound: 0,
    cleanTranscripts: 0,
    cleanTouched: 0,
    latencies: [],
    inputTokens: 0,
    outputTokens: 0,
    thoughtTokens: 0,
    tokenRecords: 0,
    byKind: Object.fromEntries(KINDS.map((k) => [k, { gold: 0, found: 0 }])),
    perTranscript: [],
  };
  for (const t of transcripts) {
    for (const f of t.fixes) agg.byKind[f.kind].gold++;
    if (t.fixes.length === 0) agg.cleanTranscripts++;
    const r = byId.get(t.id);
    let parsed = { ok: false, fixes: [], error: 'no result' };
    if (r) {
      agg.answered++;
      parsed = r.error && r.raw == null ? { ok: false, fixes: [], error: r.error } : parseModelOutput(r.raw);
      if (typeof r.latency_ms === 'number') agg.latencies.push(r.latency_ms);
      if (r.usage) {
        agg.tokenRecords++;
        agg.inputTokens += r.usage.input_tokens ?? 0;
        agg.outputTokens += r.usage.output_tokens ?? 0;
        agg.thoughtTokens += r.usage.thinking_tokens ?? 0;
      }
    }
    if (!parsed.ok) agg.invalid++;
    const s = scoreTranscript(t, parsed.fixes);
    agg.tp += s.tp;
    agg.fp += s.fp;
    agg.fn += s.fn;
    agg.correctPredictions += s.correctPredictions;
    agg.predictionCount += s.predictionCount;
    agg.trapHits += s.trapHits;
    agg.trapCount += s.trapCount;
    agg.spanNotFound += s.spanNotFound;
    if (t.fixes.length === 0 && s.predictionCount > 0) agg.cleanTouched++;
    for (const k of s.matchedKinds) agg.byKind[k].found++;
    agg.perTranscript.push({ id: t.id, parseError: parsed.ok ? null : parsed.error, ...s });
  }
  const precision = agg.predictionCount ? agg.correctPredictions / agg.predictionCount : 1;
  const goldTotal = agg.tp + agg.fn;
  const recall = goldTotal ? agg.tp / goldTotal : 1;
  const f1 = precision + recall ? (2 * precision * recall) / (precision + recall) : 0;
  const avgLatency = agg.latencies.length
    ? agg.latencies.reduce((a, b) => a + b, 0) / agg.latencies.length
    : null;
  return {
    ...agg,
    precision,
    recall,
    f1,
    invalidRate: agg.transcripts ? agg.invalid / agg.transcripts : 0,
    avgLatencyMs: avgLatency,
  };
}
