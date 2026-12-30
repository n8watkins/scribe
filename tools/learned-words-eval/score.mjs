#!/usr/bin/env node
// Scores every out/results/*.jsonl against the ground truth and prints one
// summary per model. Pass --details to also list each wrong or missed fix.
//
//   node score.mjs [--details] [--results <dir>] [--fixtures <dir>]
import { existsSync, readdirSync } from 'node:fs';
import { basename, join } from 'node:path';
import { FIXTURES_DIR, KINDS, RESULTS_DIR, loadTranscripts, readJsonl, scoreRun } from './lib.mjs';

function parseArgs(argv) {
  const args = { details: false, results: RESULTS_DIR, fixtures: FIXTURES_DIR };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--details') args.details = true;
    else if (argv[i] === '--results') args.results = argv[++i];
    else if (argv[i] === '--fixtures') args.fixtures = argv[++i];
    else {
      console.error(`unknown argument: ${argv[i]}`);
      process.exit(2);
    }
  }
  return args;
}

const pct = (x) => `${(100 * x).toFixed(1)}%`;

export function formatReport(model, s) {
  const lines = [];
  lines.push(`== ${model}`);
  lines.push(`  precision ${pct(s.precision)}  recall ${pct(s.recall)}  F1 ${pct(s.f1)}`);
  lines.push(
    `  fixes: ${s.tp}/${s.tp + s.fn} found, ${s.correctPredictions}/${s.predictionCount} predictions correct, ${s.fp} false positives (${s.spanNotFound} with a span not in the transcript)`,
  );
  lines.push(`  traps changed: ${s.trapHits}/${s.trapCount}; clean transcripts touched: ${s.cleanTouched}/${s.cleanTranscripts}`);
  lines.push(
    `  invalid or missing replies: ${s.invalid}/${s.transcripts} transcripts (${pct(s.invalidRate)}); ${s.batchesInvalid}/${s.batches} batches unparseable`,
  );
  lines.push(
    `  latency avg per batch request: ${s.avgLatencyMs == null ? 'n/a' : `${Math.round(s.avgLatencyMs)} ms`}; tokens: ${
      s.tokenRecords ? `${s.inputTokens} in, ${s.outputTokens} out, ${s.thoughtTokens} thinking` : 'n/a'
    }`,
  );
  lines.push(`  recall by kind: ${KINDS.map((k) => `${k} ${s.byKind[k].found}/${s.byKind[k].gold}`).join(', ')}`);
  return lines.join('\n');
}

function formatDetails(s) {
  const lines = [];
  for (const t of s.perTranscript) {
    const bad = t.details.filter((d) => d.verdict !== 'correct' && d.verdict !== 'noop');
    if (!bad.length && !t.missed.length && !t.parseError) continue;
    lines.push(`  ${t.id}:`);
    if (t.parseError) lines.push(`    parse error: ${t.parseError}`);
    for (const d of bad) lines.push(`    ${d.verdict}: "${d.span}" -> "${d.replacement}"`);
    for (const m of t.missed) lines.push(`    missed (${m.kind}): "${m.span}" -> "${m.replacement}"`);
  }
  return lines.join('\n');
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  const transcripts = loadTranscripts(args.fixtures);
  if (!existsSync(args.results)) {
    console.error(`no results folder at ${args.results}; run a model first`);
    process.exit(1);
  }
  const files = readdirSync(args.results).filter((f) => f.endsWith('.jsonl')).sort();
  if (!files.length) {
    console.error(`no *.jsonl results in ${args.results}`);
    process.exit(1);
  }
  for (const f of files) {
    const s = scoreRun(transcripts, readJsonl(join(args.results, f)));
    console.log(formatReport(basename(f, '.jsonl'), s));
    if (args.details) console.log(formatDetails(s));
    console.log('');
  }
}

if (import.meta.url === `file://${process.argv[1]}`) main();
