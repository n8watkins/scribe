#!/usr/bin/env node
// Validates the fixtures: every ground-truth span and trap occurs exactly once
// in its transcript, fixes and traps do not overlap, kinds and project tags are
// known, replacements are glossary terms, and prints the dataset's makeup.
import { KINDS, goldRanges, loadProjects, loadTranscripts, occurrences } from './lib.mjs';

const projects = loadProjects();
const transcripts = loadTranscripts();
const projectIds = new Set(projects.map((p) => p.id));
const glossary = new Set();
for (const p of projects) {
  for (const t of p.terms) {
    glossary.add(t.term);
    if (t.type === 'person') for (const part of t.term.split(' ')) glossary.add(part);
  }
}

const errors = [];
const ids = new Set();
const kindCounts = Object.fromEntries(KINDS.map((k) => [k, 0]));
let traps = 0;
let clean = 0;
let untagged = 0;

for (const t of transcripts) {
  const where = t.id ?? '(no id)';
  if (!/^t\d{3}$/.test(t.id ?? '')) errors.push(`${where}: bad id`);
  if (ids.has(t.id)) errors.push(`${where}: duplicate id`);
  ids.add(t.id);
  if (t.project !== null && !projectIds.has(t.project)) errors.push(`${where}: unknown project ${t.project}`);
  if (t.project === null) untagged++;
  if (typeof t.text !== 'string' || !t.text) errors.push(`${where}: missing text`);
  if (!Array.isArray(t.fixes) || !Array.isArray(t.traps)) {
    errors.push(`${where}: fixes and traps must be arrays`);
    continue;
  }
  if (t.fixes.length === 0) clean++;
  traps += t.traps.length;
  for (const f of t.fixes) {
    const n = occurrences(t.text, f.span).length;
    if (n !== 1) errors.push(`${where}: fix span "${f.span}" occurs ${n} times (must be once)`);
    if (!KINDS.includes(f.kind)) errors.push(`${where}: unknown kind ${f.kind}`);
    else kindCounts[f.kind]++;
    if (!glossary.has(f.replacement)) errors.push(`${where}: replacement "${f.replacement}" is not a glossary term`);
    if (f.span === f.replacement) errors.push(`${where}: fix "${f.span}" changes nothing`);
  }
  for (const tr of t.traps) {
    const n = occurrences(t.text, tr.span).length;
    if (n !== 1) errors.push(`${where}: trap span "${tr.span}" occurs ${n} times (must be once)`);
  }
  if (errors.length === 0) {
    const { fixes, traps: tr } = goldRanges(t);
    const all = [...fixes, ...tr].sort((a, b) => a.start - b.start);
    for (let i = 1; i < all.length; i++) {
      if (all[i].start < all[i - 1].end) {
        errors.push(`${where}: "${all[i - 1].span}" and "${all[i].span}" overlap`);
      }
    }
  }
}

const total = transcripts.length;
const fixes = Object.values(kindCounts).reduce((a, b) => a + b, 0);
console.log(`transcripts: ${total} (${clean} with no errors = ${((100 * clean) / total).toFixed(0)}%, ${untagged} untagged)`);
console.log(`fixes: ${fixes}`);
for (const k of KINDS) console.log(`  ${k}: ${kindCounts[k]}`);
console.log(`traps: ${traps}`);

if (clean / total < 0.25) errors.push(`only ${clean}/${total} transcripts are clean (need at least 25%)`);
if (errors.length) {
  console.error(`\n${errors.length} problem(s):`);
  for (const e of errors) console.error(`  ${e}`);
  process.exit(1);
}
console.log('\nfixtures OK');
