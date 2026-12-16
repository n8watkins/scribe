#!/usr/bin/env node
// Renders one prompt per batch of BATCH_SIZE transcripts into
// out/prompts/<batch>.txt, plus out/prompts/index.jsonl listing
// { batch, file, ids } in order. Every model gets the same files.
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import {
  PROMPTS_DIR,
  loadProjects,
  loadTemplate,
  loadTranscripts,
  makeBatches,
  renderPrompt,
} from './lib.mjs';

export function renderAll() {
  const projects = loadProjects();
  const template = loadTemplate();
  const batches = makeBatches(loadTranscripts());
  // Start clean so prompts from an older layout never linger.
  rmSync(PROMPTS_DIR, { recursive: true, force: true });
  mkdirSync(PROMPTS_DIR, { recursive: true });
  const index = [];
  for (const b of batches) {
    const file = `${b.batch}.txt`;
    writeFileSync(join(PROMPTS_DIR, file), renderPrompt(template, projects, b.transcripts));
    index.push({ batch: b.batch, file, ids: b.transcripts.map((t) => t.id) });
  }
  writeFileSync(join(PROMPTS_DIR, 'index.jsonl'), index.map((e) => JSON.stringify(e)).join('\n') + '\n');
  return index;
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const index = renderAll();
  console.log(`rendered ${index.length} batch prompts into ${PROMPTS_DIR}`);
}
