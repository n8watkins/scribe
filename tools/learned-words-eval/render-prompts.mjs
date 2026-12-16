#!/usr/bin/env node
// Renders one full prompt per transcript into out/prompts/<id>.txt, plus
// out/prompts/index.jsonl listing { id, file } in order. Every model gets the
// same files.
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { PROMPTS_DIR, loadProjects, loadTemplate, loadTranscripts, renderPrompt } from './lib.mjs';

export function renderAll() {
  const projects = loadProjects();
  const template = loadTemplate();
  const transcripts = loadTranscripts();
  mkdirSync(PROMPTS_DIR, { recursive: true });
  const index = [];
  for (const t of transcripts) {
    const file = `${t.id}.txt`;
    writeFileSync(join(PROMPTS_DIR, file), renderPrompt(template, projects, t));
    index.push({ id: t.id, file });
  }
  writeFileSync(join(PROMPTS_DIR, 'index.jsonl'), index.map((e) => JSON.stringify(e)).join('\n') + '\n');
  return index;
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const index = renderAll();
  console.log(`rendered ${index.length} prompts into ${PROMPTS_DIR}`);
}
