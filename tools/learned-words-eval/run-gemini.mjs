#!/usr/bin/env node
// Runs the rendered prompts through a Gemini model and writes
// out/results/<model>.jsonl (format in README.md).
//
//   node run-gemini.mjs --list-models
//   node run-gemini.mjs --model gemini-3.5-flash [--only b01,b02] [--dry-run]
//
// One request per batch of 10 transcripts (8 requests for a full run), which
// fits the free tier's 20 requests per model per day.
//
// Reads the key from the GEMINI_API_KEY environment variable only, sends it in
// a request header (never in the URL), and never prints it.
import { appendFileSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { PROMPTS_DIR, RESULTS_DIR } from './lib.mjs';
import { renderAll } from './render-prompts.mjs';

const API = 'https://generativelanguage.googleapis.com/v1beta';

function parseArgs(argv) {
  const args = { model: null, listModels: false, dryRun: false, only: null };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--list-models') args.listModels = true;
    else if (a === '--dry-run') args.dryRun = true;
    else if (a === '--model') args.model = argv[++i];
    else if (a === '--only') args.only = new Set(argv[++i].split(','));
    else {
      console.error(`unknown argument: ${a}`);
      process.exit(2);
    }
  }
  return args;
}

function apiKey() {
  const key = process.env.GEMINI_API_KEY;
  if (!key) {
    console.error('GEMINI_API_KEY is not set. Run through: pass-env run -- node tools/learned-words-eval/run-gemini.mjs ...');
    process.exit(2);
  }
  return key;
}

// Error bodies from the API do not contain the key (it travels in a header),
// but scrub it anyway before anything is printed or saved.
function scrub(text, key) {
  return key ? String(text).split(key).join('[redacted]') : String(text);
}

async function listModels(key) {
  const ids = [];
  let pageToken = '';
  do {
    const url = `${API}/models?pageSize=1000${pageToken ? `&pageToken=${encodeURIComponent(pageToken)}` : ''}`;
    const res = await fetch(url, { headers: { 'x-goog-api-key': key } });
    if (!res.ok) throw new Error(`list models: HTTP ${res.status}: ${scrub(await res.text(), key).slice(0, 500)}`);
    const body = await res.json();
    for (const m of body.models ?? []) {
      if ((m.supportedGenerationMethods ?? []).includes('generateContent')) {
        ids.push(m.name.replace(/^models\//, ''));
      }
    }
    pageToken = body.nextPageToken ?? '';
  } while (pageToken);
  return ids.sort();
}

async function generate(key, model, prompt) {
  const body = {
    contents: [{ role: 'user', parts: [{ text: prompt }] }],
    generationConfig: { temperature: 0, responseMimeType: 'application/json' },
  };
  const started = performance.now();
  let lastError = null;
  for (let attempt = 1; attempt <= 4; attempt++) {
    let res;
    try {
      res = await fetch(`${API}/models/${encodeURIComponent(model)}:generateContent`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', 'x-goog-api-key': key },
        body: JSON.stringify(body),
        signal: AbortSignal.timeout(120_000),
      });
    } catch (err) {
      // Network failure or timeout: retry like a 5xx.
      lastError = scrub(`network: ${err.cause?.message ?? err.message}`, key);
      await new Promise((r) => setTimeout(r, 2000 * attempt * attempt));
      continue;
    }
    if (res.ok) {
      const data = await res.json();
      const latency = Math.round(performance.now() - started);
      const parts = data.candidates?.[0]?.content?.parts ?? [];
      const raw = parts.filter((p) => !p.thought && typeof p.text === 'string').map((p) => p.text).join('');
      const u = data.usageMetadata ?? {};
      return {
        raw: raw || null,
        error: raw ? null : `empty reply (finishReason ${data.candidates?.[0]?.finishReason ?? 'unknown'})`,
        latency_ms: latency,
        usage: {
          input_tokens: u.promptTokenCount ?? null,
          output_tokens: u.candidatesTokenCount ?? null,
          thinking_tokens: u.thoughtsTokenCount ?? 0,
        },
        attempts: attempt,
      };
    }
    const text = scrub(await res.text(), key);
    let message = text;
    try {
      message = JSON.parse(text).error?.message ?? text;
    } catch {
      // keep the raw body
    }
    lastError = `HTTP ${res.status}: ${message.replace(/\s+/g, ' ').slice(0, 400)}`;
    // A per-day quota does not come back with retries: stop at once.
    if (res.status === 429 && /per ?day/i.test(message)) {
      return { raw: null, error: lastError, latency_ms: null, usage: null, attempts: attempt, quotaExhausted: true };
    }
    if (res.status !== 429 && res.status < 500) break;
    await new Promise((r) => setTimeout(r, 2000 * attempt * attempt));
  }
  return {
    raw: null,
    error: lastError,
    latency_ms: null,
    usage: null,
    attempts: 4,
  };
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const index = renderAll().filter((e) => !args.only || args.only.has(e.batch));
  console.log(`rendered ${index.length} batch prompts into ${PROMPTS_DIR}`);

  if (args.dryRun) {
    console.log('dry run: stopping before any network call');
    return;
  }
  const key = apiKey();
  if (args.listModels) {
    for (const id of await listModels(key)) console.log(id);
    return;
  }
  if (!args.model) {
    console.error('pass --model <id> (see --list-models)');
    process.exit(2);
  }

  mkdirSync(RESULTS_DIR, { recursive: true });
  const finalPath = join(RESULTS_DIR, `${args.model}${args.only ? '.only' : ''}.jsonl`);
  // Each result is appended to a .partial file as soon as it arrives, so a
  // crash keeps the work done; it replaces the results file only once the run
  // completes, so a failed rerun never wipes an earlier good run. The scorer
  // reads only *.jsonl, and a run limited with --only gets its own name.
  const outPath = `${finalPath}.partial`;
  writeFileSync(outPath, '');
  let count = 0;
  let failures = 0;
  for (const { batch, file, ids } of index) {
    const prompt = readFileSync(join(PROMPTS_DIR, file), 'utf8');
    const r = await generate(key, args.model, prompt);
    if (r.error) failures++;
    const { quotaExhausted, ...record } = r;
    appendFileSync(outPath, JSON.stringify({ batch, ids, model: args.model, ...record }) + '\n');
    count++;
    process.stdout.write(`${batch} ${r.error ? `ERROR ${r.error.slice(0, 200)}` : `${r.latency_ms} ms`}\n`);
    if (quotaExhausted) {
      console.error(`daily quota for ${args.model} is used up; stopping (results so far are in ${outPath})`);
      process.exit(3);
    }
  }
  renameSync(outPath, finalPath);
  console.log(`wrote ${count} batch results (${failures} request errors) to ${finalPath}`);
}

main().catch((err) => {
  console.error(scrub(err.stack ?? err, process.env.GEMINI_API_KEY));
  process.exit(1);
});
