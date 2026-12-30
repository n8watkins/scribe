// Records in a real browser, with a made-up sound as the microphone, and
// compares what comes out with it. Nothing is played and no real microphone is
// opened. The hub is a stand-in here: `hear.test.ts` checks the real one.
//
//   npm run check-microphone
//
// The browser is the installed Chrome, or the one in CHROME_PATH.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createContext, runInContext } from "node:vm";
import { chromium } from "playwright-core";

const page = join(import.meta.dirname, "..", "page");
const port = Number(process.env.PORT ?? 47704);
const origin = `http://localhost:${port}`;
const RATE = 16_000;
const step = (words) => console.log(`- ${words}`);

// ---- Made-up sounds ----

/** The same numbers every time, from -1 to 1. */
function random(seed) {
  let state = seed;
  return () => {
    state = (Math.imul(state, 1_664_525) + 1_013_904_223) | 0;
    return state / 2 ** 31;
  };
}

/** Noise below 2 kHz that comes in syllables, with silence wherever `isPause` says so. */
function speech(seconds, rate, isPause) {
  const next = random(7);
  const samples = new Int16Array(Math.round(seconds * rate));
  const every = rate / 4000;
  let [from, to, index] = [next(), next(), 0];
  for (let at = 0; at < samples.length; at += 1) {
    while (at >= (index + 1) * every) [from, to, index] = [to, next(), index + 1];
    if (isPause(at / rate)) continue;
    const part = at / every - index;
    samples[at] = (from + (to - from) * part) * 9000 * (0.55 + 0.45 * Math.sin((at / rate) * 25));
  }
  return samples;
}

function wave(samples, rate) {
  const header = Buffer.alloc(44);
  header.write("RIFF", 0);
  header.writeUInt32LE(36 + samples.byteLength, 4);
  header.write("WAVEfmt ", 8);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(rate, 24);
  header.writeUInt32LE(rate * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write("data", 36);
  header.writeUInt32LE(samples.byteLength, 40);
  return Buffer.concat([header, bytesOf(samples)]);
}
const bytesOf = (samples) => Buffer.from(samples.buffer, samples.byteOffset, samples.byteLength);
const digest = (bytes) => createHash("sha256").update(bytes).digest("hex");

/** The samples of a WAV, after a look at its header: exactly what `src/hear.ts` takes. */
function samplesOf(file, most = 28) {
  assert.deepEqual(file.subarray(0, 44), wave(new Int16Array((file.length - 44) / 2), RATE).subarray(0, 44));
  assert.ok(file.length - 44 <= most * RATE * 2, `a piece of ${(file.length - 44) / RATE / 2} s`);
  return new Int16Array(new Uint8Array(file.subarray(44)).buffer);
}

// ---- The audio thread's part, by itself ----

const workletCode = await readFile(join(page, "microphone-worklet.js"), "utf8");

/** Runs samples of any rate through the worklet, in the browser's steps of 128. */
function resample(samples, sampleRate) {
  const blocks = [];
  let Processor;
  const context = createContext({
    sampleRate,
    AudioWorkletProcessor: class {
      port = { postMessage: (block) => blocks.push(block) };
    },
    registerProcessor: (_, made) => (Processor = made),
  });
  runInContext(workletCode, context);
  const processor = new Processor();
  for (let at = 0; at < samples.length; at += 128) assert.equal(processor.process([[samples.subarray(at, at + 128)]]), true);
  processor.port.onmessage();
  assert.equal(processor.process([[]]), false);
  assert.deepEqual(blocks.map(({ last }) => last), [...blocks.slice(1).map(() => false), true]);
  return Int16Array.from(blocks.flatMap((block) => [...block.samples]));
}

for (const rate of [8000, 16_000, 22_050, 44_100, 48_000, 96_000]) {
  const tone = (pitch, seconds = 1) => Float32Array.from({ length: Math.round(rate * seconds) }, (_, at) => 0.5 * Math.sin((2 * Math.PI * pitch * at) / rate));
  for (const pitch of [100, 1000, 3000, 5500].filter((one) => one < rate * 0.4)) {
    const got = resample(tone(pitch), rate);
    assert.equal(got.length, RATE, `${rate}: ${got.length} samples a second`);
    // Not only the right loudness: every sample is where it belongs.
    const off = got.subarray(200, -200).reduce((worst, value, at) => Math.max(worst, Math.abs(value / 32_767 - 0.5 * Math.sin((2 * Math.PI * pitch * (at + 200)) / RATE))), 0);
    assert.ok(off < 0.01, `${pitch} Hz at ${rate}: off by ${off}`);
  }
  // What 16,000 samples a second can't hold must be gone, not come back as another tone.
  for (const pitch of [9500, 12_000, 20_000].filter((one) => one < rate / 2)) {
    const loudest = Math.max(...resample(tone(pitch), rate).subarray(200, -200).map(Math.abs));
    assert.ok(loudest < 32_767 * 0.5 * 0.003, `${pitch} Hz at ${rate}: ${loudest}`);
  }
  // Nothing drifts: ten minutes are ten minutes.
  assert.equal(resample(new Float32Array(rate * 600), rate).length, RATE * 600);
}
step("every rate becomes 16,000 samples a second, in time and without tones that weren't there");

// ---- A stand-in for the hub, with the page's own files and headers ----

const headers = Object.fromEntries(
  (await readFile(join(page, "_headers"), "utf8"))
    .split("\n")
    .filter((line) => line.startsWith("  "))
    .map((line) => [line.slice(2, line.indexOf(": ")), line.slice(line.indexOf(": ") + 2)]),
);
const TYPES = { html: "text/html", js: "text/javascript" };
const files = {
  "index.html": `<!doctype html><title>Check</title><link rel="icon" href="icon-64.png">${["stand-in.js", "microphone.js", "sounds.js", "boot.js"].map((name) => `<script src="${name}" defer></script>`).join("")}`,
  "stand-in.js": "function startHub(...handed) { globalThis.handed = handed; }",
};
/** 40 minutes, with a pause every 24 seconds. */
const forty = speech(2400, RATE, (second) => second < 2390 && second % 24 > 23.4);
/** What the stand-in heard, and how it answers. */
let heard = [];
let token = "first";
let answer = () => [200, { text: "" }];

const server = createServer(async (request, response) => {
  const path = new URL(request.url, origin).pathname.slice(1) || "index.html";
  const send = (status, type, body) => response.writeHead(status, { ...headers, "content-type": type }).end(body);
  if (path === "forty") return send(200, "application/octet-stream", bytesOf(forty));
  if (path === "api/start") return send(200, "application/json", JSON.stringify({ token }));
  if (path === "api/hear") {
    const body = Buffer.concat(await Array.fromAsync(request));
    const [status, data] = request.headers["x-hub-token"] === token ? answer(body, request) : [403, { error: "bad_token" }];
    return send(status, "application/json", JSON.stringify(data));
  }
  const content = files[path] ?? (await readFile(join(page, path)).catch(() => null));
  if (content === null) return send(404, "text/plain", "");
  return send(200, TYPES[path.split(".").at(-1)] ?? "application/octet-stream", content);
});
await new Promise((resolve) => server.listen(port, "localhost", resolve));

// ---- The browser ----

const scratch = await mkdtemp(join(tmpdir(), "scribe-hub-microphone-"));
const FILE_RATE = 48_000;
const said = speech(41, FILE_RATE, (second) => (second > 17 && second < 17.7) || (second > 34 && second < 34.7));
await writeFile(join(scratch, "said.wav"), wave(said, FILE_RATE));

const problems = [];
const open = async (allowed = true) => {
  const context = await chromium.launchPersistentContext(join(scratch, "profile"), {
    headless: true,
    ...(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : { channel: "chrome" }),
    args: ["--mute-audio", "--use-fake-device-for-media-stream", `--use-file-for-fake-audio-capture=${join(scratch, "said.wav")}%noloop`],
  });
  if (allowed) await context.grantPermissions(["microphone"], { origin });
  // Remembers what was opened, to see that it is closed again.
  await context.addInitScript(() => {
    globalThis.opened = { tracks: [], contexts: [], asked: [], persisted: 0, handedOver: [] };
    const { mediaDevices, storage } = navigator;
    if (!mediaDevices) return;
    const real = mediaDevices.getUserMedia.bind(mediaDevices);
    mediaDevices.getUserMedia = async (wanted) => {
      opened.asked.push(wanted.audio);
      // As it was said, for the comparison: Chrome's clean-up changes the sound.
      const stream = await real({ audio: { ...wanted.audio, noiseSuppression: false, autoGainControl: false } });
      opened.tracks.push(...stream.getTracks());
      return stream;
    };
    const Real = AudioContext;
    globalThis.AudioContext = class extends Real {
      constructor() {
        super();
        opened.contexts.push(this);
      }
    };
    const Node = AudioWorkletNode;
    globalThis.AudioWorkletNode = class extends Node {
      constructor(...all) {
        super(...all);
        this.port.addEventListener("message", ({ data }) => opened.handedOver.push(...data.samples));
      }
    };
    const persist = storage.persist.bind(storage);
    storage.persist = () => ((opened.persisted += 1), persist());
    globalThis.isReleased = () => opened.tracks.every(({ readyState }) => readyState === "ended") && opened.contexts.every(({ state }) => state === "closed");
    globalThis.untilReleased = async () => {
      for (let left = 100; left > 0 && !isReleased(); left -= 1) await new Promise((resolve) => setTimeout(resolve, 20));
      return isReleased();
    };
  });
  const tab = await context.newPage();
  tab.setDefaultTimeout(120_000);
  tab.on("console", (message) => message.type() === "error" && problems.push(message.text()));
  tab.on("pageerror", (error) => problems.push(String(error)));
  await tab.goto(origin);
  await tab.waitForFunction(() => globalThis.handed);
  return { context, tab };
};
/** Nothing but the errors that a step is about may show up in the browser's console. */
const quiet = (expected = /^$/) => {
  assert.deepEqual(problems.filter((problem) => !expected.test(problem)), []);
  problems.length = 0;
};

let browser;
try {
  // ---- Refused ----

  browser = await open(false);
  const refused = await browser.tab.evaluate(async () => {
    const names = [await openMicrophone({ onLevel() {}, onPiece() {} }).catch(({ name }) => name)];
    const real = navigator.mediaDevices.getUserMedia;
    for (const name of ["NotFoundError", "NotReadableError"]) {
      navigator.mediaDevices.getUserMedia = () => Promise.reject(new DOMException("", name));
      names.push(await openMicrophone({ onLevel() {}, onPiece() {} }).catch((error) => error.name));
    }
    navigator.mediaDevices.getUserMedia = real;
    return { names, contexts: opened.contexts.length, released: await untilReleased() };
  });
  assert.deepEqual(refused, { names: ["NotAllowedError", "NotFoundError", "NotReadableError"], contexts: 3, released: true });
  quiet();
  await browser.context.close();
  step("a refusal keeps the browser's name for it, and leaves nothing open");

  // ---- Spoken, in real time ----

  browser = await open();
  const recorded = await browser.tab.evaluate(async () => {
    const [levels, pieces, times] = [[], [], []];
    const microphone = await openMicrophone({
      onLevel: (level) => levels.push(level),
      onPiece: (piece) => (pieces.push(piece), times.push(performance.now())),
    });
    const begun = performance.now();
    const live = opened.tracks.map(({ readyState }) => readyState);
    await new Promise((resolve) => setTimeout(resolve, 38_000));
    const before = pieces.length;
    const [first, second] = [microphone.stop(), microphone.stop()];
    await first;
    const after = pieces.length;
    const took = performance.now() - begun;
    await second;
    const bytes = await Promise.all(pieces.map(async (piece) => Array.from(new Uint8Array(await piece.arrayBuffer()))));
    return { levels, before, after, took, live, bytes, types: pieces.map(({ type }) => type), asked: opened.asked, handedOver: opened.handedOver, released: await untilReleased(), rate: opened.contexts[0].sampleRate };
  });
  assert.deepEqual(recorded.asked, [{ channelCount: 1, echoCancellation: false, noiseSuppression: true, autoGainControl: true }]);
  assert.deepEqual([recorded.live, recorded.released], [["live"], true]);
  assert.deepEqual([recorded.before, recorded.after], [2, 3]);
  assert.deepEqual([...new Set(recorded.types)], ["audio/wav"]);
  const perSecond = recorded.levels.length / (recorded.took / 1000);
  assert.ok(perSecond > 13 && perSecond < 17, `${perSecond} levels a second`);
  assert.ok(recorded.levels.every((level) => level >= 0 && level <= 1) && Math.max(...recorded.levels) > 0.6 && Math.min(...recorded.levels) === 0);

  const spoken = recorded.bytes.map((bytes) => samplesOf(Buffer.from(bytes)));
  const joined = Int16Array.from(spoken.flatMap((samples) => [...samples]));
  // Exactly what the audio thread handed over: at the cuts, nothing is lost or doubled.
  const begin = recorded.handedOver.length - joined.length;
  assert.ok(begin >= 0 && recorded.handedOver.slice(0, begin).every((sample) => sample === 0), "sound was left out at the beginning");
  assert.ok(joined.every((sample, at) => sample === recorded.handedOver[begin + at]), "a sample was lost, doubled or changed");
  const source = resample(Float32Array.from(said, (sample) => sample / 32_768), FILE_RATE);
  const alike = (at, there, length) => {
    let [both, one, other] = [0, 0, 0];
    for (let i = 0; i < length; i += 1) {
      const [a, b] = [joined[at + i], source[there + i] ?? 0];
      both += a * b;
      one += a * a;
      other += b * b;
    }
    return { like: both / Math.sqrt(one * other || 1), loud: Math.sqrt(other / length) };
  };
  // How far the recording is behind the source, looked up in a few places.
  let shift = { like: 0, by: 0 };
  for (let at = RATE; shift.like < 0.95 && at < 10 * RATE; at += RATE) {
    for (let by = -RATE / 2; by < 3 * RATE; by += 1) {
      const { like } = alike(at, at + by, 2000);
      if (like > shift.like) shift = { like, by };
    }
  }
  assert.ok(shift.like > 0.95, `nothing like it in the source: ${shift.like}`);
  // Chrome's made-up microphone and its audio thread have clocks of their own.
  // Now and then a buffer of 10 ms is left out or added between them, before
  // the sound gets here. Everything after that is compared exactly, above.
  const BUFFER = RATE / 100;
  let [compared, wrong, jumps] = [0, 0, 0];
  let by = null;
  const fits = (at, there) => Math.max(...[-2, -1, 0, 1, 2].map((more) => alike(at, there + more, 1600).like)) > 0.95;
  for (let at = 0; at + 1600 <= joined.length; at += 800) {
    if (alike(at, at + shift.by, 1600).loud < 500) continue;
    compared += 1;
    if (by !== null && fits(at, at + by)) continue;
    const found = Array.from({ length: 41 }, (_, i) => (by ?? shift.by) + (i - 20) * BUFFER).find((one) => fits(at, at + one));
    if (found === undefined) wrong += 1;
    else [by, jumps] = [found, jumps + (by === null ? 0 : 1)];
  }
  assert.ok(compared > 650, `only ${compared} places compared`);
  // Where a buffer is missing, the sound is like neither side of it. How often
  // that happens depends on how busy the computer is.
  assert.ok(wrong < compared * 0.15, `${wrong} of ${compared} places are not in the source, ${jumps} jumps`);
  assert.ok(joined.length / RATE > 37.5 && joined.length / RATE < 39.5, `${joined.length / RATE} s`);
  // Both cuts are in the pauses.
  const cuts = [spoken[0].length, spoken[0].length + spoken[1].length].map((at) => (at + shift.by) / RATE);
  assert.ok(cuts[0] > 16.9 && cuts[0] < 17.8 && cuts[1] > 33.9 && cuts[1] < 34.8, `cut at ${cuts}`);
  quiet();
  step(`${(joined.length / RATE).toFixed(1)} s from Chrome's microphone (${recorded.rate} Hz) are the source (${compared} places compared, ${jumps} jumps of Chrome's own), cut at ${cuts.map((at) => at.toFixed(2)).join(" and ")} s`);

  // ---- Every way to end ----

  const ends = await browser.tab.evaluate(async () => {
    const wait = (time) => new Promise((resolve) => setTimeout(resolve, time));
    const begin = async () => {
      const seen = { pieces: 0, ended: 0, levels: 0 };
      const microphone = await openMicrophone({ onLevel: () => (seen.levels += 1), onPiece: () => (seen.pieces += 1), onEnd: () => (seen.ended += 1) });
      await wait(300);
      return { seen, microphone };
    };
    const canceled = await begin();
    canceled.microphone.cancel();
    const levels = canceled.seen.levels;
    await wait(300);
    await canceled.microphone.stop();
    const quiet = canceled.seen.levels === levels;
    const first = await untilReleased();

    const unplugged = await begin();
    const track = opened.tracks.at(-1);
    track.stop();
    track.dispatchEvent(new Event("ended"));
    await wait(300);
    const second = await untilReleased();
    return { canceled: canceled.seen.pieces, quiet, first, unplugged: [unplugged.seen.pieces, unplugged.seen.ended], second };
  });
  assert.deepEqual(ends, { canceled: 0, quiet: true, first: true, unplugged: [1, 1], second: true });

  // Left while it recorded: the last piece is delivered, and mostly even kept.
  // No browser promises that, so one of these may be missing.
  for (let time = 0; time < 6; time += 1) {
    await browser.tab.evaluate(async (id) => {
      await openMicrophone({ onLevel() {}, onPiece: (piece) => handed[2].add(id, piece) });
      await new Promise((resolve) => setTimeout(resolve, 600));
    }, `tx_left_${time}`);
    await browser.tab.goto(`${origin}/?${time}`);
    await browser.tab.waitForFunction(() => globalThis.handed);
  }
  const left = await browser.tab.evaluate(async () => {
    const sounds = handed[2];
    const list = await sounds.list();
    for (const { id } of list) await sounds.drop(id);
    return list.map(({ seconds, pieces }) => seconds > 0.3 && pieces === 1);
  });
  assert.ok(left.length >= 4 && left.every(Boolean), `of 6 pages that were left, ${left.length} kept their last piece`);
  quiet();
  step("stopping, canceling, unplugging and leaving the page all let go of the microphone");

  // ---- 40 minutes, at a faster clock, with a hub that is often busy ----

  let asked = 0;
  answer = (body, request) => {
    asked += 1;
    assert.equal(request.headers["content-type"], "audio/wav");
    if (asked % 6 === 0 || (asked > 40 && asked < 46)) return [503, { error: "busy" }];
    heard.push(samplesOf(body));
    return [200, { text: `piece ${heard.length}` }];
  };
  // Signed in again elsewhere: the page's token is old, so the first piece is refused once.
  token = "second";
  const long = await browser.tab.evaluate(async () => {
    const [talk, , sounds] = handed;
    const all = new Int16Array(await (await fetch("/forty")).arrayBuffer());
    // The microphone and the audio thread, but as fast as the page can take it.
    const real = { getUserMedia: navigator.mediaDevices.getUserMedia, node: globalThis.AudioWorkletNode, context: globalThis.AudioContext };
    const port = { onmessage: null, postMessage: () => port.onmessage({ data: { samples: new Int16Array(all.subarray(at, at + 311)), last: true } }) };
    let at = 0;
    navigator.mediaDevices.getUserMedia = async () => new MediaStream();
    globalThis.AudioWorkletNode = class {
      port = port;
      connect() {}
    };
    globalThis.AudioContext = class {
      state = "running";
      audioWorklet = { addModule: async () => undefined };
      resume = async () => undefined;
      close = async () => undefined;
      createMediaStreamSource = () => ({ connect: (node) => node });
    };

    const texts = [];
    const sizes = [];
    let tries = 0;
    let line = Promise.resolve();
    let count = 0;
    const kept = [];
    const opening = openMicrophone({
      onLevel() {},
      onPiece(piece) {
        const number = (count += 1);
        sizes.push(piece.size);
        kept.push(sounds.add("tx_long", piece));
        // As the page does it: one after the other, each until it is heard.
        line = line.then(async () => {
          for (;;) {
            tries += 1;
            const { status, data } = await talk("POST", "hear", piece);
            if (status === 200) {
              texts.push(data.text);
              await kept[number - 1];
              return sounds.heard("tx_long", number);
            }
            if (status !== 503) throw new Error(`${status} ${data.error}`);
            await new Promise((resolve) => setTimeout(resolve, 2));
          }
        });
      },
    });
    while (!port.onmessage) await new Promise((resolve) => setTimeout(resolve, 1));
    const feed = () => {
      port.onmessage({ data: { samples: all.slice(at, at + 1067), last: false } });
      at += 1067;
    };
    feed();
    const microphone = await opening;
    while (at + 1067 < all.length) {
      for (let i = 0; i < 400 && at + 1067 < all.length; i += 1) feed();
      await new Promise((resolve) => setTimeout(resolve));
    }
    // The audio thread still has these when it is told to stop.
    port.postMessage = () => port.onmessage({ data: { samples: all.slice(at), last: true } });
    await microphone.stop();
    await Promise.all([line, ...kept]);
    Object.assign(navigator.mediaDevices, { getUserMedia: real.getUserMedia });
    globalThis.AudioWorkletNode = real.node;
    globalThis.AudioContext = real.context;

    const found = await sounds.find("tx_long");
    const whole = await found.open();
    const hash = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", await whole.slice(44).arrayBuffer())), (byte) => byte.toString(16).padStart(2, "0")).join("");
    const third = await sounds.piece("tx_long", 2);
    // Only the length is asked of the player: nothing plays.
    const player = document.createElement("audio");
    player.preload = "metadata";
    player.src = URL.createObjectURL(whole);
    const length = await new Promise((resolve) => {
      player.onloadedmetadata = () => resolve(player.duration);
      player.onerror = () => resolve(player.error.message);
    });
    return { texts, sizes, tries, hash, length, seconds: found.seconds, type: whole.type, third: third.size, none: await sounds.piece("tx_long", 100), list: await sounds.list(), room: await sounds.room(), persisted: opened.persisted };
  });
  const all = digest(bytesOf(forty));
  assert.equal(long.texts.length, 100);
  assert.deepEqual(long.texts, long.texts.map((_, at) => `piece ${at + 1}`));
  assert.ok(long.tries > 115, `${long.tries} tries`);
  assert.equal(digest(Buffer.concat(heard.map(bytesOf))), all, "what the hub heard");
  assert.equal(long.hash, all, "what the browser kept");
  assert.deepEqual([long.seconds, long.type, long.third, long.none, long.persisted], [2400, "audio/wav", long.sizes[2], null, 1]);
  assert.ok(Math.abs(long.length - 2400) < 0.1, `the player says ${long.length}`);
  assert.equal(long.list.length, 1);
  const { made, ...rest } = long.list[0];
  assert.deepEqual(rest, { id: "tx_long", seconds: 2400, pieces: 100, heard: 100 });
  assert.ok(Math.abs(Date.now() - made) < 120_000);
  assert.ok(long.room.used > 70e6 && long.room.free > 0, JSON.stringify(long.room));
  // Each cut lies in a pause.
  let end = 0;
  for (const samples of heard.slice(0, -1)) {
    end += samples.length;
    assert.ok((end / RATE) % 24 > 23.4, `cut at ${end / RATE} s`);
  }
  quiet(/status of (403|503)/);
  step(`40 minutes came as 100 pieces in ${long.tries} tries, in order, and every sample is there, at the hub and in the browser`);

  // ---- Somebody who never pauses, and somebody who says nothing ----

  const shapes = await browser.tab.evaluate(async () => {
    const run = async (seconds, sampleAt) => {
      const pieces = [];
      const cancel = [navigator.mediaDevices.getUserMedia, globalThis.AudioWorkletNode, globalThis.AudioContext];
      let port;
      navigator.mediaDevices.getUserMedia = async () => new MediaStream();
      globalThis.AudioWorkletNode = class {
        port = (port = { onmessage: null, postMessage: () => port.onmessage({ data: { samples: new Int16Array(0), last: true } }) });
        connect() {}
      };
      globalThis.AudioContext = class {
        audioWorklet = { addModule: async () => undefined };
        resume = async () => undefined;
        close = async () => undefined;
        createMediaStreamSource = () => ({ connect: (node) => node });
      };
      const opening = openMicrophone({ onLevel() {}, onPiece: (piece) => pieces.push(piece) });
      while (!port?.onmessage) await new Promise((resolve) => setTimeout(resolve, 1));
      port.onmessage({ data: { samples: new Int16Array([1]), last: false } });
      const microphone = await opening;
      const all = Int16Array.from({ length: seconds * 16_000 - 1 }, (_, at) => sampleAt(at + 1));
      // In uneven parts, also larger than a whole piece.
      for (let at = 0, size = 1; at < all.length; at += size, size = size > 500_000 ? 7 : size * 3) port.onmessage({ data: { samples: all.slice(at, at + size), last: false } });
      await microphone.stop();
      [navigator.mediaDevices.getUserMedia, globalThis.AudioWorkletNode, globalThis.AudioContext] = cancel;
      const back = new Int16Array(await new Blob(await Promise.all(pieces.map((piece) => piece.slice(44).arrayBuffer()))).arrayBuffer());
      return { lengths: pieces.map(({ size }) => (size - 44) / 32_000), same: back.length === all.length + 1 && back[0] === 1 && all.every((sample, at) => sample === back[at + 1]) };
    };
    const tone = (at) => Math.round(8000 * Math.sin(at / 5));
    return {
      never: await run(100, tone),
      // Quieter for a quarter of a second at 20 s, but no pause.
      dip: await run(30, (at) => (at > 320_000 && at < 324_000 ? tone(at) >> 2 : tone(at))),
      nothing: await run(40, () => 0),
    };
  });
  assert.ok(shapes.never.same && shapes.dip.same && shapes.nothing.same, "a sample was lost, doubled or changed");
  assert.ok(shapes.never.lengths.every((length) => length <= 28) && shapes.never.lengths.length >= 4, String(shapes.never.lengths));
  assert.ok(shapes.dip.lengths[0] > 20 && shapes.dip.lengths[0] < 20.25, String(shapes.dip.lengths));
  assert.ok(shapes.nothing.lengths.every((length) => length <= 28), String(shapes.nothing.lengths));
  quiet();
  step("without a pause, the cut is at the quietest moment, before 28 seconds");

  // ---- Cut off ----

  await browser.tab.evaluate(async () => {
    const wave = (samples) => new Blob([new Uint8Array(44), new Int16Array(samples)], { type: "audio/wav" });
    for (const seconds of [15, 16, 17]) await handed[2].add("tx_cut", wave(seconds * 16_000));
    await handed[2].heard("tx_cut", 1);
    await handed[2].heard("tx_nobody", 1);
  });
  await browser.tab.goto("chrome://crash").catch(() => undefined);
  await browser.context.close();
  browser = await open();
  const cut = await browser.tab.evaluate(async () => {
    const sounds = handed[2];
    // One more piece, in a page that knows nothing of the others yet.
    await sounds.add("tx_cut", new Blob([new Uint8Array(44), new Int16Array(16_000)], { type: "audio/wav" }));
    const list = await sounds.list();
    const { seconds } = await sounds.find("tx_cut");
    await sounds.drop("tx_long");
    return { list: list.map(({ id, pieces, heard }) => ({ id, pieces, heard })), seconds, gone: [await sounds.find("tx_long"), await sounds.piece("tx_long", 0)], left: (await sounds.list()).map(({ id }) => id) };
  });
  assert.deepEqual(cut, {
    list: [{ id: "tx_cut", pieces: 4, heard: 1 }, { id: "tx_long", pieces: 100, heard: 100 }],
    seconds: 49,
    gone: [null, null],
    left: ["tx_cut"],
  });
  step("after a crash and a new start, every finished piece is still there");

  // ---- Full ----

  // In a new browser: this one still remembers how much room there was.
  await browser.context.close();
  browser = await open();
  const cdp = await browser.context.newCDPSession(browser.tab);
  await cdp.send("Storage.overrideQuotaForOrigin", { origin, quotaSize: 4_000_000 });
  const full = await browser.tab.evaluate(async () => {
    const sounds = handed[2];
    await sounds.drop("tx_cut");
    // Chrome packs what it stores, and noise is what it can't make smaller.
    const piece = () => new Blob([new Uint8Array(44), ...Array.from({ length: 15 }, () => crypto.getRandomValues(new Uint8Array(60_000)))], { type: "audio/wav" });
    // All at once: none may be written after one that failed.
    const results = await Promise.allSettled(Array.from({ length: 12 }, () => sounds.add("tx_full", piece())));
    const [one] = await sounds.list();
    const pieces = await Promise.all(Array.from({ length: 12 }, async (_, at) => (await sounds.piece("tx_full", at)) !== null));
    return { names: results.map(({ reason }) => reason?.name ?? "kept"), count: one?.pieces, pieces, size: (await (await sounds.find("tx_full"))?.open())?.size };
  });
  const keptPieces = full.names.indexOf("QuotaExceededError");
  assert.ok(keptPieces > 0, JSON.stringify(full));
  assert.deepEqual(full.names, full.names.map((_, at) => (at < keptPieces ? "kept" : "QuotaExceededError")));
  assert.deepEqual(full.pieces, full.names.map((name) => name === "kept"));
  assert.deepEqual([full.count, full.size], [keptPieces, 44 + keptPieces * 900_000]);
  quiet();
  step(`on a full device ${keptPieces} pieces are kept without a gap, and the next one says QuotaExceededError`);
} finally {
  await browser?.context.close();
  server.close();
  await rm(scratch, { recursive: true, force: true });
}
console.log("The microphone works.");
