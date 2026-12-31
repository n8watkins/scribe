/**
 * Turns what was said into the page's microphone into text. The sound is held
 * only while the request runs: it is never stored or logged, and neither are
 * the words. `docs/HUB.md`, section 7.
 */
import { json, problem, readBytes } from "./body";
import type { Env } from "./settings";

const MODEL = "@cf/openai/whisper-large-v3-turbo";

/** The one kind of sound that `page/microphone.js` makes: 16-bit samples of one channel, 16,000 a second. */
const RATE = 16_000;
const HEADER = 44;
const LONGEST = HEADER + 30 * RATE * 2;

/** What Workers AI says instead of a text: https://developers.cloudflare.com/workers-ai/platform/errors/ */
const USED_UP = "3036";
const TIMED_OUT = "3007";
const NO_ROOM = "3040";

export async function hear(request: Request, env: Env, now: number): Promise<Response> {
  if (!env.AI) return problem(503, "cannot_hear");
  if (!/^audio\/wav\s*(;|$)/i.test(request.headers.get("content-type") ?? "")) return problem(415, "not_sound");
  const sound = await readBytes(request, LONGEST);
  if (!sound) return problem(413, "too_long");
  if (!isWave(sound)) return problem(415, "not_sound");
  // Whisper makes up sentences when nobody speaks. Silence never gets there, and costs nothing.
  if (isSilent(new Int16Array(sound.buffer, HEADER))) return json({ text: "" });

  let heard: Ai_Cf_Openai_Whisper_Large_V3_Turbo_Output;
  try {
    heard = (await env.AI.run(MODEL, {
      audio: sound.toBase64(),
      task: "transcribe",
      // Noise without a voice is taken out before the model listens.
      vad_filter: true,
      condition_on_previous_text: false,
    })) as typeof heard;
  } catch (error) {
    // The code comes first, as in "3036: You have used up ...".
    const code = /\b\d{4}\b/.exec(error instanceof Error ? error.message : "")?.[0];
    if (code === USED_UP) return json({ error: "used_up" }, 429, { "retry-after": String(untilMidnight(now)) });
    if (code === NO_ROOM || code === TIMED_OUT) return json({ error: "busy" }, 503, { "retry-after": "5" });
    throw error;
  }
  if (typeof heard?.text !== "string") throw new Error("no text");
  // Nothing was left after the noise was taken out, so nobody said this.
  if (heard.transcription_info?.duration_after_vad === 0) return json({ text: "" });
  return json({ text: heard.text.trim() });
}

/** Only the plainest header, the one that the page writes. */
function isWave(sound: Uint8Array): boolean {
  if (sound.length < HEADER || sound.length % 2 !== 0) return false;
  const view = new DataView(sound.buffer);
  const letters = (at: number) => String.fromCharCode(...sound.subarray(at, at + 4));
  return (
    letters(0) === "RIFF" &&
    letters(8) === "WAVE" &&
    letters(12) === "fmt " &&
    view.getUint32(16, true) === 16 &&
    view.getUint16(20, true) === 1 &&
    view.getUint16(22, true) === 1 &&
    view.getUint32(24, true) === RATE &&
    view.getUint16(34, true) === 16 &&
    letters(36) === "data" &&
    view.getUint32(40, true) === sound.length - HEADER
  );
}

const TENTH = RATE / 10;
/** 55 dB below the loudest there is. Quiet speech is some 15 dB above it, and a silent room below. */
const QUIET = (32_768 * 10 ** (-55 / 20)) ** 2;

/**
 * Whether no tenth of a second is loud enough to be a voice. Every fourth
 * sample tells as much about that as all of them, in a quarter of the time.
 */
function isSilent(samples: Int16Array): boolean {
  for (let start = 0; start < samples.length; start += TENTH) {
    const end = Math.min(start + TENTH, samples.length);
    let sum = 0;
    let count = 0;
    for (let at = start; at < end; at += 4) {
      const sample = samples[at]!;
      sum += sample * sample;
      count += 1;
    }
    if (sum / count >= QUIET) return false;
  }
  return true;
}

/** The free amount comes back at 00:00 UTC. In seconds. */
const untilMidnight = (now: number) => Math.ceil((86_400_000 - (now % 86_400_000)) / 1000);
